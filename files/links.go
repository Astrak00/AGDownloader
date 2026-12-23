package files

import (
	"fmt"
	"html"
	"net/url"
	"path/filepath"
	"strings"

	"github.com/Astrak00/AGDownloader/types"
)

const linksFileName = "links.html"

// link is a resource of a course that points to another web page
type link struct {
	section string
	name    string
	url     string
}

// linksFile creates a web page with the links of the course, grouped by section
func linksFile(courseName string, links []link, courseDir string) types.FileStore {
	var page strings.Builder
	title := html.EscapeString(courseName)
	fmt.Fprintf(&page, "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>%s</title>\n</head>\n<body>\n<h1>%s</h1>\n", title, title)

	for i, l := range links {
		if i == 0 || links[i-1].section != l.section {
			if i > 0 {
				page.WriteString("</ul>\n")
			}
			fmt.Fprintf(&page, "<h2>%s</h2>\n<ul>\n", html.EscapeString(l.section))
		}
		name, address := html.EscapeString(l.name), html.EscapeString(l.url)
		if isWebURL(l.url) {
			fmt.Fprintf(&page, "<li><a href=\"%s\">%s</a></li>\n", address, name)
		} else {
			fmt.Fprintf(&page, "<li>%s: %s</li>\n", name, address)
		}
	}
	page.WriteString("</ul>\n</body>\n</html>\n")

	content := []byte(page.String())
	return types.FileStore{
		FileName:   linksFileName,
		Dir:        filepath.Join(courseDir, linksFileName),
		ModuleName: "links",
		Size:       int64(len(content)),
		Content:    content,
	}
}

// isWebURL avoids creating links that execute code, like the ones starting with "javascript:"
func isWebURL(address string) bool {
	parsed, err := url.Parse(address)
	return err == nil && (parsed.Scheme == "http" || parsed.Scheme == "https")
}
