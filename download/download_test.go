package download

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"

	"github.com/Astrak00/AGDownloader/errorlog"
	"github.com/Astrak00/AGDownloader/types"
)

func TestDownloadFileWritesSuccessfulResponse(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write([]byte("course material"))
	}))
	defer server.Close()

	target := filepath.Join(t.TempDir(), "course", "file.txt")
	err := downloadFile(context.Background(), types.FileStore{
		FileName: "file.txt",
		FileURL:  server.URL,
		Dir:      target,
	}, &atomic.Int64{})
	if err != nil {
		t.Fatalf("downloadFile returned error: %v", err)
	}

	got, err := os.ReadFile(target)
	if err != nil {
		t.Fatalf("failed to read downloaded file: %v", err)
	}
	if string(got) != "course material" {
		t.Fatalf("downloaded content = %q, want %q", got, "course material")
	}
}

func TestDownloadFileRejectsNonSuccessStatus(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "not found", http.StatusNotFound)
	}))
	defer server.Close()

	target := filepath.Join(t.TempDir(), "missing.txt")
	err := downloadFile(context.Background(), types.FileStore{
		FileName: "missing.txt",
		FileURL:  server.URL,
		Dir:      target,
	}, &atomic.Int64{})
	if err == nil {
		t.Fatal("expected error for non-2xx response")
	}
	if !strings.Contains(err.Error(), "404") {
		t.Fatalf("error = %q, want HTTP status code", err)
	}
	if _, statErr := os.Stat(target); !os.IsNotExist(statErr) {
		t.Fatalf("expected failed download not to create target file, stat err: %v", statErr)
	}
}

func TestDownloadFileHandlesJSONResponses(t *testing.T) {
	largeJSON := `{"data":"` + strings.Repeat("a", 100*1024) + `"}`
	tests := map[string]struct {
		body    string
		wantErr error
	}{
		"moodle error":     {`{"error":"bad token","errorcode":"invalidtoken"}`, types.ErrInvalidToken},
		"small json file":  {`{"exercise":1}`, nil},
		"larger json file": {largeJSON, nil},
	}
	for name, tt := range tests {
		t.Run(name, func(t *testing.T) {
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Content-Type", "application/json; charset=utf-8")
				_, _ = w.Write([]byte(tt.body))
			}))
			defer server.Close()

			target := filepath.Join(t.TempDir(), "file.json")
			err := downloadFile(context.Background(), types.FileStore{FileName: "file.json", FileURL: server.URL, Dir: target}, &atomic.Int64{})
			if !errors.Is(err, tt.wantErr) {
				t.Fatalf("error = %v, want %v", err, tt.wantErr)
			}
			got, readErr := os.ReadFile(target)
			if tt.wantErr != nil {
				if !os.IsNotExist(readErr) {
					t.Fatal("expected the error not to be saved as a file")
				}
				return
			}
			if string(got) != tt.body {
				t.Fatalf("downloaded %d bytes, want %d", len(got), len(tt.body))
			}
		})
	}
}

func TestViewHidesProgressDetailsWhenFinished(t *testing.T) {
	m := model{downloadedBytes: &atomic.Int64{}, totalFiles: 1, completedFiles: 1, currentFile: "slides.pdf", errs: []string{"failed.pdf"}}
	if view := m.View(); !strings.Contains(view, "slides.pdf") || !strings.Contains(view, "to quit") {
		t.Fatalf("expected current file and quit hint while downloading, got %q", view)
	}

	updated, _ := m.Update(doneMsg{})
	view := updated.View()
	if strings.Contains(view, "slides.pdf") || strings.Contains(view, "to quit") {
		t.Fatalf("expected no current file nor quit hint when finished, got %q", view)
	}
	if !strings.Contains(view, "failed.pdf") {
		t.Fatalf("expected errors to stay visible when finished, got %q", view)
	}
}

func TestDownloadFileWithRetryOnlyRetriesTemporaryErrors(t *testing.T) {
	oldBackoff := initialBackoff
	initialBackoff = time.Millisecond
	defer func() { initialBackoff = oldBackoff }()

	tests := map[int]int32{
		http.StatusNotFound:            1,
		http.StatusTooManyRequests:     maxRetries + 1,
		http.StatusInternalServerError: maxRetries + 1,
	}
	for status, wantRequests := range tests {
		var requests atomic.Int32
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			requests.Add(1)
			w.WriteHeader(status)
		}))
		file := types.FileStore{FileURL: server.URL, Dir: filepath.Join(t.TempDir(), "file")}
		if err := downloadFileWithRetry(context.Background(), file, &atomic.Int64{}); err == nil {
			t.Errorf("status %d: expected an error", status)
		}
		server.Close()
		if requests.Load() != wantRequests {
			t.Errorf("status %d: made %d requests, want %d", status, requests.Load(), wantRequests)
		}
	}
}

func TestInterruptedDownloadKeepsPreviousFile(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Length", "100")
		_, _ = w.Write([]byte("incomplete"))
	}))
	defer server.Close()

	target := filepath.Join(t.TempDir(), "file.txt")
	if err := os.WriteFile(target, []byte("previous"), 0644); err != nil {
		t.Fatal(err)
	}
	var downloaded atomic.Int64
	if err := downloadFile(context.Background(), types.FileStore{FileURL: server.URL, Dir: target}, &downloaded); err == nil {
		t.Fatal("expected an error for an incomplete response")
	}
	if got, _ := os.ReadFile(target); string(got) != "previous" {
		t.Errorf("content = %q, want the previous file", got)
	}
	if _, err := os.Stat(target + partialSuffix); !os.IsNotExist(err) {
		t.Error("expected the partial file to be removed")
	}
	if downloaded.Load() != 0 {
		t.Errorf("downloaded bytes = %d, want 0", downloaded.Load())
	}
}

func TestPendingFilesSkipsOnlyCompleteAndCurrentFiles(t *testing.T) {
	path := filepath.Join(t.TempDir(), "file.txt")
	if err := os.WriteFile(path, []byte("12345"), 0644); err != nil {
		t.Fatal(err)
	}
	future := time.Now().Add(time.Hour).Unix()
	tests := map[string]struct {
		file types.FileStore
		want bool
	}{
		"same file":         {types.FileStore{Dir: path, Size: 5}, false},
		"missing":           {types.FileStore{Dir: path + "2", Size: 5}, true},
		"different size":    {types.FileStore{Dir: path, Size: 6}, true},
		"unknown size":      {types.FileStore{Dir: path}, true},
		"modified remotely": {types.FileStore{Dir: path, Size: 5, TimeModified: future}, true},
	}
	for name, tt := range tests {
		if got := len(pendingFiles([]types.FileStore{tt.file})) == 1; got != tt.want {
			t.Errorf("%s: pending = %t, want %t", name, got, tt.want)
		}
	}
}

func TestDownloadAllStopsWhenCancelled(t *testing.T) {
	started := make(chan struct{}, 100)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		started <- struct{}{}
		<-r.Context().Done()
	}))
	defer server.Close()

	files := make([]types.FileStore, 20)
	for i := range files {
		files[i] = types.FileStore{FileURL: server.URL, Dir: filepath.Join(t.TempDir(), "file")}
	}
	ctx, cancel := context.WithCancel(context.Background())
	finished := make(chan struct{})
	go func() {
		defer close(finished)
		downloadAll(ctx, files, 3, &atomic.Int64{}, func(tea.Msg) { t.Error("unexpected result after cancelling") })
	}()
	<-started
	cancel()
	select {
	case <-finished:
	case <-time.After(5 * time.Second):
		t.Fatal("downloads did not stop")
	}
}

func TestErrorLogDoesNotIncludeToken(t *testing.T) {
	dir := t.TempDir()
	logger, err := errorlog.New(dir)
	if err != nil {
		t.Fatal(err)
	}
	m := model{downloadedBytes: &atomic.Int64{}, totalFiles: 1, errorLogger: logger}
	m.Update(errorMsg{file: types.FileStore{FileURL: "https://example.com/a.pdf?forcedownload=1&token=SECRET"}, err: errors.New("failed")})
	path := logger.GetLogFilePath()
	logger.Close()
	content, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(content), "SECRET") || !strings.Contains(string(content), "example.com/a.pdf") {
		t.Fatalf("expected the URL without the token, got %s", content)
	}
}

func TestNumWorkers(t *testing.T) {
	for _, tt := range []struct{ requested, files, want int }{{10, 100, 10}, {10, 3, 3}, {-1, 1000, types.MaxConnections}, {-5, 4, 4}} {
		if got := numWorkers(tt.requested, tt.files); got != tt.want {
			t.Errorf("numWorkers(%d, %d) = %d, want %d", tt.requested, tt.files, got, tt.want)
		}
	}
}

func TestFilesWithContentAreSavedOnlyWhenTheyChange(t *testing.T) {
	file := types.FileStore{Dir: filepath.Join(t.TempDir(), "links.html"), Content: []byte("one"), Size: 3}
	save := func() {
		t.Helper()
		if err := downloadFile(context.Background(), file, &atomic.Int64{}); err != nil {
			t.Fatal(err)
		}
	}
	if isDownloaded(file) {
		t.Fatal("expected the file to be pending")
	}
	save()
	if !isDownloaded(file) {
		t.Fatal("expected the file to be up to date")
	}
	file.Content = []byte("two") // Same size
	if isDownloaded(file) {
		t.Fatal("expected the modified file to be pending")
	}
}

func TestRemainingTime(t *testing.T) {
	if got := remainingTime(10*time.Second, 25, 100); got != ", 30s left" {
		t.Errorf("remaining time = %q", got)
	}
	for _, got := range []string{remainingTime(time.Second, 25, 100), remainingTime(10*time.Second, 0, 100), remainingTime(10*time.Second, 100, 100)} {
		if got != "" {
			t.Errorf("remaining time = %q, want none", got)
		}
	}
}

func TestSmallFilesDoNotWaitForTheBigOnes(t *testing.T) {
	const count = 10
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/big" {
			<-r.Context().Done() // The big files never finish
		}
	}))
	defer server.Close()

	dir := t.TempDir()
	files := make([]types.FileStore, 2*count)
	for i := range files {
		path := "/big"
		if i >= count {
			path = "/small"
		}
		files[i] = types.FileStore{FileURL: server.URL + path, Dir: filepath.Join(dir, fmt.Sprint(i))}
	}
	ctx, cancel := context.WithCancel(context.Background())
	results := make(chan tea.Msg, len(files))
	finished := make(chan struct{})
	go func() {
		defer close(finished)
		downloadAll(ctx, files, smallFilesShare, &atomic.Int64{}, func(msg tea.Msg) { results <- msg })
	}()
	for i := range count {
		select {
		case msg := <-results:
			if _, ok := msg.(progressMsg); !ok {
				t.Errorf("result = %v, want a completed file", msg)
			}
		case <-time.After(5 * time.Second):
			t.Fatalf("only %d small files were completed", i)
		}
	}
	cancel()
	<-finished
}

func TestProgressCounter(t *testing.T) {
	m := model{downloadedBytes: &atomic.Int64{}, totalFiles: 4, completedFiles: 1, totalBytes: 5_000_000_000}
	m.downloadedBytes.Store(4_000_000_000)
	if view := m.View(); !strings.Contains(view, "25.0%") || !strings.Contains(view, "Completed: 1/4") || strings.Contains(view, "GB") {
		t.Errorf("expected the progress by files, got %q", view)
	}
	m.counterMB = true
	if view := m.View(); !strings.Contains(view, "80.0%") || !strings.Contains(view, "4.00 of 5.00 GB") {
		t.Errorf("expected the progress by data, got %q", view)
	}
}

func TestFormatData(t *testing.T) {
	for _, tt := range []struct {
		downloaded, total int64
		want              string
	}{{46_600_000, 5_641_200_000, "0.05 of 5.64 GB"}, {46_600_000, 178_000_000, "46.6 of 178.0 MB"}, {46_600_000, 0, "46.6 MB"}} {
		if got := formatData(tt.downloaded, tt.total); got != tt.want {
			t.Errorf("formatData(%d, %d) = %q, want %q", tt.downloaded, tt.total, got, tt.want)
		}
	}
}
