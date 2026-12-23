package cookies

import (
	"encoding/base64"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestCookieToTokenReturnsTokenFromSuccessfulResponse(t *testing.T) {
	wantCookie := "session-cookie"
	wantToken := "mobile-token"
	encoded := base64.StdEncoding.EncodeToString([]byte("ignored:::" + wantToken))

	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if got := r.Header.Get("Cookie"); got != fmt.Sprintf("MoodleSessionag=%s", wantCookie) {
			t.Fatalf("Cookie header = %q, want MoodleSessionag=%s", got, wantCookie)
		}
		_, _ = w.Write([]byte("token=" + encoded))
	}))
	defer server.Close()

	oldTokenURL := tokenURL
	tokenURL = server.URL
	defer func() { tokenURL = oldTokenURL }()

	if got := CookieToToken(wantCookie); got != wantToken {
		t.Fatalf("CookieToToken() = %q, want %q", got, wantToken)
	}
}

func TestCookieToTokenReturnsEmptyStringWhenTokenCannotBeParsed(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte("no token here"))
	}))
	defer server.Close()

	oldTokenURL := tokenURL
	tokenURL = server.URL
	defer func() { tokenURL = oldTokenURL }()

	if got := CookieToToken("session-cookie"); got != "" {
		t.Fatalf("CookieToToken() = %q, want empty string", got)
	}
}
