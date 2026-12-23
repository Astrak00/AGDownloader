package token

import (
	"os"
	"testing"

	"github.com/Astrak00/AGDownloader/types"
)

// useTemporaryDirs avoids using the real saved token
func useTemporaryDirs(t *testing.T) {
	configDir := t.TempDir()
	for _, variable := range []string{"HOME", "XDG_CONFIG_HOME", "AppData"} {
		t.Setenv(variable, configDir)
	}
	t.Chdir(t.TempDir())
}

func checkToken(t *testing.T, want string) {
	t.Helper()
	if got, saved := ObtainToken(); got != want || !saved {
		t.Fatalf("ObtainToken() = %q, %t, want %q, true", got, saved, want)
	}
}

func TestTokenIsAvailableFromAnyDirectory(t *testing.T) {
	useTemporaryDirs(t)
	saveToken("saved-token")
	checkToken(t, "saved-token")
	t.Chdir(t.TempDir())
	checkToken(t, "saved-token")
}

func TestTokenFromCurrentDirectoryIsMigrated(t *testing.T) {
	useTemporaryDirs(t)
	if err := os.WriteFile(types.TokenFile, []byte("old-token\n"), 0600); err != nil {
		t.Fatal(err)
	}
	checkToken(t, "old-token")
	t.Chdir(t.TempDir())
	checkToken(t, "old-token")
}

func TestRenewedTokenReplacesTheOneInTheCurrentDirectory(t *testing.T) {
	useTemporaryDirs(t)
	if err := os.WriteFile(types.TokenFile, []byte("expired-token"), 0600); err != nil {
		t.Fatal(err)
	}
	saveToken("new-token")
	checkToken(t, "new-token")
}
