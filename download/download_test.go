package download

import (
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Astrak00/AGDownloader/types"
)

func TestDownloadFileWritesSuccessfulResponse(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write([]byte("course material"))
	}))
	defer server.Close()

	target := filepath.Join(t.TempDir(), "course", "file.txt")
	err := downloadFile(types.FileStore{
		FileName: "file.txt",
		FileURL:  server.URL,
		Dir:      target,
	})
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
	err := downloadFile(types.FileStore{
		FileName: "missing.txt",
		FileURL:  server.URL,
		Dir:      target,
	})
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
			err := downloadFile(types.FileStore{FileName: "file.json", FileURL: server.URL, Dir: target})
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
	m := model{totalFiles: 1, completedFiles: 1, currentFile: "slides.pdf", errs: []string{"failed.pdf"}}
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
