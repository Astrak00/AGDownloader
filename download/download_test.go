package download

import (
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
