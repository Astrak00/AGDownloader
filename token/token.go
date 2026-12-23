package token

import (
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"strings"

	"github.com/Astrak00/AGDownloader/cookies"
	"github.com/Astrak00/AGDownloader/types"
	webui "github.com/Astrak00/AGDownloader/webUI"
)

// ObtainToken gets the token saved by a previous execution or asks the user for it and saves it.
// Returns the token and whether it was already saved, in which case it may have expired.
func ObtainToken() (string, bool) {
	path := tokenPath()
	if token := readToken(path); token != "" {
		return token, true
	}

	// Previous versions saved the token in the current directory
	if token := readToken(types.TokenFile); token != "" {
		if path != types.TokenFile {
			saveToken(token)
		}
		return token, true
	}

	return RequestToken(), false
}

// tokenPath returns the file where the token is saved, which is the same wherever the program is executed
func tokenPath() string {
	configDir, err := os.UserConfigDir()
	if err != nil {
		return types.TokenFile
	}
	return filepath.Join(configDir, "AGDownloader", types.TokenFile)
}

// readToken returns the token saved in the file, or an empty string if there is none
func readToken(path string) string {
	data, err := os.ReadFile(path)
	if err != nil {
		if !errors.Is(err, os.ErrNotExist) {
			log.Printf("Error reading the saved token: %v\n", err)
		}
		return ""
	}
	return strings.TrimSpace(string(data))
}

// RequestToken asks the user to log in and saves the new token, replacing the saved one if there was any.
// Returns an empty string if the token could not be obtained.
func RequestToken() string {
	// get token from cookie using web popup
	fmt.Println("Opening browser to obtain cookie...")
	cookie := webui.AskForCookieWeb()
	if cookie == "" {
		cookie = cookies.AskForCookie()
	}
	token := cookies.CookieToToken(cookie)

	saveToken(token)

	return token
}

// saveToken saves the token to be able to read it in future executions
func saveToken(token string) {
	if token == "" {
		return
	}

	path := tokenPath()
	err := os.MkdirAll(filepath.Dir(path), 0700)
	if err == nil {
		err = os.WriteFile(path, []byte(token), 0600)
	}
	if err != nil {
		// The token can still be used in this execution
		log.Printf("Error saving the token: %v\n", err)
		return
	}
	fmt.Println("Token saved to", path)
}
