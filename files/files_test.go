package files

import (
	"testing"

	"github.com/Astrak00/AGDownloader/types"
)

func TestShouldDownloadHonorsExcludeMap(t *testing.T) {
	includeMap := types.FileIncludeExcludeMap{}
	excludeMap := types.FileIncludeExcludeMap{"mp4": {}}

	if shouldDownload("lecture.mp4", includeMap, excludeMap) {
		t.Fatal("expected excluded extension to be skipped")
	}

	if !shouldDownload("slides.pdf", includeMap, excludeMap) {
		t.Fatal("expected non-excluded extension to be downloaded")
	}
}

func TestShouldDownloadIncludeMapTakesPrecedence(t *testing.T) {
	includeMap := types.FileIncludeExcludeMap{"pdf": {}}
	excludeMap := types.FileIncludeExcludeMap{"pdf": {}}

	if !shouldDownload("slides.pdf", includeMap, excludeMap) {
		t.Fatal("expected included extension to be downloaded even when also excluded")
	}

	if shouldDownload("video.mp4", includeMap, excludeMap) {
		t.Fatal("expected non-included extension to be skipped")
	}
}

func TestShouldDownloadNormalizesFileExtension(t *testing.T) {
	includeMap := types.FileIncludeExcludeMap{"pdf": {}}
	excludeMap := types.FileIncludeExcludeMap{}

	if !shouldDownload("SLIDES.PDF", includeMap, excludeMap) {
		t.Fatal("expected extension comparison to be case-insensitive")
	}
}

func TestNewExtensionSetNormalizesUserInput(t *testing.T) {
	set := NewExtensionSet([]string{"pdf", ".PPTX", " docx", "*.zip", "", " "})
	for _, ext := range []string{"pdf", "pptx", "docx", "zip"} {
		if _, ok := set[ext]; !ok {
			t.Errorf("extension %q missing from %v", ext, set)
		}
	}
	if len(set) != 4 {
		t.Errorf("set = %v, want 4 extensions", set)
	}
}
