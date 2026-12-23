package cookies

import (
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strings"
)

const URLToken = "https://aulaglobal.uc3m.es/admin/tool/mobile/launch.php?service=moodle_mobile_app&passport=82.93261629596182&urlscheme=moodlemobile"

var tokenURL = URLToken

func CookieToToken(cookie string) string {
	// This function will convert the cookie to the token
	token, err := getToken(cookie)
	if err == nil {
		return token
	}
	token, shouldNotReturn := extractTokenFromError(err)
	if shouldNotReturn {
		return ""
	}
	return token
}

func getToken(cookie string) (string, error) {
	// Set the URL and headers
	client := &http.Client{}
	req, err := http.NewRequest("GET", tokenURL, nil)
	if err != nil {
		return "", err
	}

	// Add Cookie header
	cookieValue := fmt.Sprintf("MoodleSessionag=%s", cookie)
	req.Header.Add("Cookie", cookieValue)

	// Send the request
	resp, err := client.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()

	// Read response body
	body, err := io.ReadAll(resp.Body)
	if err != nil {
		return "", err
	}

	// Match token in the response
	re := regexp.MustCompile(`token=([^&]+)$`)
	matches := re.FindStringSubmatch(string(body))
	if matches == nil || len(matches) < 2 {
		return "", errors.New("failed to find token in response")
	}

	token := matches[1]
	// Remove everything from `=` to the end
	parts := strings.Split(token, ")")
	if len(parts) < 1 {
		return "", errors.New("failed to parse token")
	}

	// Decode base64 token
	decodedToken, err := base64.StdEncoding.DecodeString(parts[0])
	if err != nil {
		return "", errors.New("failed to decode base64 token")
	}

	decodedTokenStrComplete := string(decodedToken)
	decodedParts := strings.Split(decodedTokenStrComplete, ":::")
	if len(decodedParts) < 2 {
		return "", errors.New("failed to parse decoded token")
	}

	decodedTokenStr := decodedParts[1]
	return decodedTokenStr, nil
}

// extractTokenFromError is the usual way of getting the token: Moodle redirects to
// moodlemobile://token=..., which http.Client rejects, leaving the token in the error message
func extractTokenFromError(err error) (string, bool) {
	// Aplpy a regex to get the token: r"token=([^&]+)$"
	// Decode the token from base64
	// Split the token by ":::" and get the second part
	// Print the token
	// Convert from byte array to string and split by ":::"
	pattern := regexp.MustCompile(`token=([^&]+)$`)
	matches := pattern.FindStringSubmatch(err.Error())

	if matches == nil {
		fmt.Println("Regex not found in the error")
		return "", true
	}

	token := matches[1]
	token = strings.Replace(token, ")", "", -1)
	parts := strings.Split(token, "\"")
	if len(parts) < 1 {
		fmt.Println("No token found")
		return "", true
	}

	decodedToken, err := base64.StdEncoding.DecodeString(parts[0])
	if err != nil {
		fmt.Println("Token:", err)
		return "", true
	}

	decodedTokenList := strings.Split(string(decodedToken), ":::")
	// Moodle sends "siteid:::token", plus a third ":::privatetoken" field when the token is new
	// or the user has just logged in
	if len(decodedTokenList) < 2 {
		fmt.Println("\":::\" not found in the token")
		return "", true
	}

	token = decodedTokenList[1]
	return token, false
}
