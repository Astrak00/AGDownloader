package main

import (
	"errors"
	"fmt"
	"io"
	"net/http"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Astrak00/AGDownloader/files"
	"github.com/Astrak00/AGDownloader/types"
)

const (
	invalidTokenJSON = `{"exception":"moodle_exception","errorcode":"invalidtoken","message":"bad"}`
	accessErrorJSON  = `{"exception":"moodle_exception","errorcode":"nopermission","message":"no access"}`
	siteInfoXML      = `<KEY name="fullname"><VALUE>Name</VALUE></KEY><KEY name="userid"><VALUE>1</VALUE></KEY>`
)

// fakeAulaGlobal answers every request with the result of calling the function, given the Moodle webservice function
type fakeAulaGlobal func(wsfunction string, query map[string][]string) (string, error)

func (f fakeAulaGlobal) RoundTrip(r *http.Request) (*http.Response, error) {
	body, err := f(r.URL.Query().Get("wsfunction"), r.URL.Query())
	if err != nil {
		return nil, err
	}
	return &http.Response{StatusCode: http.StatusOK, Body: io.NopCloser(strings.NewReader(body)), Header: http.Header{}, Request: r}, nil
}

func useFakeAulaGlobal(t *testing.T, fake fakeAulaGlobal) {
	oldTransport := types.HTTPClient.Transport
	types.HTTPClient.Transport = fake
	t.Cleanup(func() { types.HTTPClient.Transport = oldTransport })
}

func TestFetchCoursesReportsInvalidToken(t *testing.T) {
	for _, timeline := range []bool{false, true} {
		t.Run(fmt.Sprintf("timeline=%t", timeline), func(t *testing.T) {
			requests := 0
			useFakeAulaGlobal(t, func(string, map[string][]string) (string, error) {
				requests++
				return invalidTokenJSON, nil
			})
			_, err := fetchCourses(types.ProgramArgs{UserToken: "token", Timeline: timeline})
			if !errors.Is(err, types.ErrInvalidToken) {
				t.Fatalf("error = %v, want ErrInvalidToken", err)
			}
			if requests != 1 {
				t.Fatalf("made %d requests, want 1 as an invalid token must not be retried", requests)
			}
		})
	}
}

func TestFetchCoursesReportsCourseErrors(t *testing.T) {
	useFakeAulaGlobal(t, func(wsfunction string, _ map[string][]string) (string, error) {
		if wsfunction == "core_webservice_get_site_info" {
			return siteInfoXML, nil
		}
		return accessErrorJSON, nil
	})
	if _, err := fetchCourses(types.ProgramArgs{UserToken: "token"}); err == nil {
		t.Fatal("expected the course error to be returned")
	}
}

func TestGetUserInfoSucceedsOnLastRetry(t *testing.T) {
	requests := 0
	useFakeAulaGlobal(t, func(string, map[string][]string) (string, error) {
		requests++
		if requests <= maxUserInfoRetries {
			return "", errors.New("temporary error")
		}
		return siteInfoXML, nil
	})
	user, err := getUserInfoWithRetries("token")
	if err != nil || user.UserID != "1" {
		t.Fatalf("user = %+v, error = %v", user, err)
	}
}

func TestListAllResourcesKeepsGoodCourses(t *testing.T) {
	const filesPerCourse = 250 // More than the 100 files per course that used to block the program
	useFakeAulaGlobal(t, func(_ string, query map[string][]string) (string, error) {
		switch query["courseid"][0] {
		case "denied":
			return accessErrorJSON, nil
		case "offline":
			return "", errors.New("connection reset")
		}
		file := `{"type":"file","filename":"a.pdf","fileurl":"https://example.com/a.pdf?forcedownload=1"}`
		return `[{"name":"Section","modules":[{"contents":[` + strings.Repeat(file+",", filesPerCourse-1) + file + `]}]}]`, nil
	})

	courses := []types.Course{{Name: "Denied", ID: "denied"}, {Name: "Good", ID: "good"}, {Name: "Offline", ID: "offline"}}
	found, errs := files.ListAllResources(courses, "SECRET", t.TempDir(), nil, nil, nil)
	paths := make(map[string]bool)
	for _, file := range found {
		paths[file.Dir] = true
	}
	if len(paths) != len(found) {
		t.Errorf("%d files share only %d paths", len(found), len(paths))
	}
	if len(found) != filesPerCourse {
		t.Errorf("found %d files, want %d", len(found), filesPerCourse)
	}
	if len(errs) != 2 {
		t.Fatalf("errors = %v, want 2", errs)
	}
	for _, err := range errs {
		if strings.Contains(err.Error(), "SECRET") {
			t.Errorf("error includes the token: %v", err)
		}
	}
}

func TestSectionNames(t *testing.T) {
	useFakeAulaGlobal(t, func(string, map[string][]string) (string, error) {
		section := func(name, summary string) string {
			return fmt.Sprintf(`{"name":%q,"summary":%q,"modules":[{"name":"m","contents":[{"type":"file","filename":"a.pdf","fileurl":"https://x/a?b=1"}]}]}`, name, summary)
		}
		return "[" + strings.Join([]string{
			section("General", ""), section("Tema 1", "<p>Intro</p>"), section("Tema 2", "<p>&nbsp;</p>"), section("Tema 3", strings.Repeat("text ", 100)),
		}, ",") + "]", nil
	})
	found, errs := files.ListAllResources([]types.Course{{Name: "C", ID: "1"}}, "token", "", nil, nil, nil)
	if len(errs) > 0 {
		t.Fatal(errs)
	}
	for i, want := range []string{"C/a.pdf", "C/Intro/a.pdf", "C/Tema 2/a.pdf", "C/Tema 3/a.pdf"} {
		if got := filepath.ToSlash(found[i].Dir); got != want {
			t.Errorf("path = %q, want %q", got, want)
		}
	}
}
