package files

import (
	"strings"
	"testing"
)

func TestLinksFile(t *testing.T) {
	file := linksFile("Redes <1>", []link{
		{"Tema 1", "Web & más", "https://example.com/?a=1&b=2"},
		{"Tema 1", "Script", "javascript:alert(1)"},
		{"Tema 2", "Otra", "http://example.com"},
	}, "dir")
	page := string(file.Content)
	for _, want := range []string{
		"<h1>Redes &lt;1&gt;</h1>",
		`<a href="https://example.com/?a=1&amp;b=2">Web &amp; más</a>`,
		`<a href="http://example.com">Otra</a>`,
	} {
		if !strings.Contains(page, want) {
			t.Errorf("page does not contain %q:\n%s", want, page)
		}
	}
	if strings.Contains(page, `href="javascript`) {
		t.Error("the page has a link that executes code")
	}
	if got := strings.Count(page, "<h2>Tema 1</h2>"); got != 1 || strings.Count(page, "<ul>") != strings.Count(page, "</ul>") {
		t.Errorf("links are not grouped correctly:\n%s", page)
	}
}
