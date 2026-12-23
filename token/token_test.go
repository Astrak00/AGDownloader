package token

import (
	"os"
	"testing"

	"github.com/Astrak00/AGDownloader/types"
)

func TestObtainTokenReadsSavedToken(t *testing.T) {
	t.Chdir(t.TempDir())
	if err := os.WriteFile(types.TokenDir, []byte("saved-token\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if got, saved := ObtainToken(); got != "saved-token" || !saved {
		t.Fatalf("ObtainToken() = %q, %t, want saved-token, true", got, saved)
	}
}
