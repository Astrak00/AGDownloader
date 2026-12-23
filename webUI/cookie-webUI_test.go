package webui

import "testing"

func TestIsLoggedInPage(t *testing.T) {
	tests := map[string]bool{
		"https://aulaglobal.uc3m.es/":                                        true,
		"https://aulaglobal.uc3m.es/my/":                                     true,
		"https://aulaglobal.uc3m.es/course/view.php?id=1":                    true,
		"https://aulaglobal.uc3m.es/login/index.php":                         false,
		"https://aulaglobal.uc3m.es/auth/saml2/login.php":                    false,
		"https://login.uc3m.es/CAS/login?service=https://aulaglobal.uc3m.es": false,
		"https://sso.uc3m.es/?target=aulaglobal.uc3m.es":                     false,
		"about:blank": false,
	}
	for address, want := range tests {
		if got := isLoggedInPage(address); got != want {
			t.Errorf("isLoggedInPage(%q) = %t, want %t", address, got, want)
		}
	}
}
