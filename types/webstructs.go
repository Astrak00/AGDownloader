package types

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"time"
)

// ErrInvalidToken is returned when AulaGlobal rejects the token (wrong or expired)
var ErrInvalidToken = errors.New("invalid or expired token")

type WebCourse []struct {
	Hiddenbynumsections int `json:"hiddenbynumsections"`
	ID                  int `json:"id"`
	Modules             []struct {
		Afterlink        *string `json:"afterlink"`
		Availabilityinfo string  `json:"availabilityinfo,omitempty"`
		Completion       int     `json:"completion,omitempty"`
		Contents         []struct {
			Author         *string `json:"author"`
			Filename       string  `json:"filename"`
			Filepath       *string `json:"filepath"`
			Filesize       int64   `json:"filesize"`
			Fileurl        string  `json:"fileurl"`
			Isexternalfile bool    `json:"isexternalfile"`
			License        *string `json:"license"`
			Mimetype       string  `json:"mimetype,omitempty"`
			Sortorder      *int    `json:"sortorder"`
			Timecreated    *int    `json:"timecreated"`
			Timemodified   int64   `json:"timemodified"`
			Type           string  `json:"type"`
			Userid         *int    `json:"userid"`
		} `json:"contents,omitempty"`
		Contentsinfo *struct {
			Filescount     int      `json:"filescount"`
			Filessize      int      `json:"filessize"`
			Lastmodified   int      `json:"lastmodified"`
			Mimetypes      []string `json:"mimetypes"`
			Repositorytype string   `json:"repositorytype"`
		} `json:"contentsinfo,omitempty"`
		Contextid  int    `json:"contextid"`
		Customdata string `json:"customdata"`
		Dates      []struct {
			Dataid    string `json:"dataid"`
			Label     string `json:"label"`
			Timestamp int    `json:"timestamp"`
		} `json:"dates"`
		Description         string `json:"description"`
		Downloadcontent     int    `json:"downloadcontent"`
		ID                  int    `json:"id"`
		Indent              int    `json:"indent"`
		Instance            int    `json:"instance"`
		Modicon             string `json:"modicon"`
		Modname             string `json:"modname"`
		Modplural           string `json:"modplural"`
		Name                string `json:"name"`
		Noviewlink          bool   `json:"noviewlink"`
		Onclick             string `json:"onclick"`
		URL                 string `json:"url,omitempty"`
		Uservisible         bool   `json:"uservisible"`
		Visible             int    `json:"visible"`
		Visibleoncoursepage int    `json:"visibleoncoursepage"`
	} `json:"modules"`
	Name          string `json:"name"`
	Section       int    `json:"section"`
	Summary       string `json:"summary"`
	Summaryformat int    `json:"summaryformat"`
	Uservisible   bool   `json:"uservisible"`
	Visible       int    `json:"visible"`
}

type WebUser []struct {
	Category                 int    `json:"category"`
	Completed                any    `json:"completed"`
	Completionhascriteria    bool   `json:"completionhascriteria"`
	Completionusertracked    bool   `json:"completionusertracked"`
	Displayname              string `json:"displayname"`
	Enablecompletion         any    `json:"enablecompletion"`
	Enddate                  any    `json:"enddate"`
	Format                   any    `json:"format"`
	Fullname                 string `json:"fullname"`
	Hidden                   bool   `json:"hidden"`
	ID                       int    `json:"id"`
	Idnumber                 string `json:"idnumber"`
	Isfavourite              bool   `json:"isfavourite"`
	Lang                     string `json:"lang"`
	Lastaccess               any    `json:"lastaccess"`
	Marker                   any    `json:"marker"`
	Overviewfiles            []any  `json:"overviewfiles"`
	Progress                 any    `json:"progress"`
	Shortname                string `json:"shortname"`
	Showactivitydates        bool   `json:"showactivitydates"`
	Showcompletionconditions any    `json:"showcompletionconditions"`
	Showgrades               any    `json:"showgrades"`
	Startdate                int    `json:"startdate"`
	Summary                  string `json:"summary"`
	Summaryformat            int    `json:"summaryformat"`
	Timemodified             any    `json:"timemodified"`
	Visible                  int    `json:"visible"`
}

type TimelineCourses struct {
	Courses []struct {
		ID                       int    `json:"id"`
		Fullname                 string `json:"fullname"`
		Shortname                string `json:"shortname"`
		Idnumber                 string `json:"idnumber"`
		Summary                  string `json:"summary"`
		Summaryformat            int    `json:"summaryformat"`
		Startdate                int    `json:"startdate"`
		Enddate                  int    `json:"enddate"`
		Visible                  bool   `json:"visible"`
		Showactivitydates        bool   `json:"showactivitydates"`
		Showcompletionconditions any    `json:"showcompletionconditions"`
		Fullnamedisplay          string `json:"fullnamedisplay"`
		Viewurl                  string `json:"viewurl"`
		Courseimage              string `json:"courseimage"`
		Progress                 int    `json:"progress"`
		Hasprogress              bool   `json:"hasprogress"`
		Isfavourite              bool   `json:"isfavourite"`
		Hidden                   bool   `json:"hidden"`
		Showshortname            bool   `json:"showshortname"`
		Coursecategory           string `json:"coursecategory"`
	} `json:"courses"`
}

// MaxConnections is the maximum number of simultaneous downloads, to avoid overloading AulaGlobal
const MaxConnections = 50

// DefaultConnections is the number of simultaneous downloads if the user does not choose one. It does not depend on
// the cores of the computer, as the limit is the network, and using 16 only saved about a second when it was measured
const DefaultConnections = 8

// HTTPClient is shared by all the requests to AulaGlobal, so the connections are reused.
// The default client only keeps 2 idle connections per host, opening new ones for most of the files
var HTTPClient = newHTTPClient()

func newHTTPClient() *http.Client {
	transport := http.DefaultTransport.(*http.Transport).Clone()
	transport.MaxIdleConnsPerHost = MaxConnections
	transport.ResponseHeaderTimeout = time.Minute
	return &http.Client{Transport: transport}
}

// HideURL removes the URL from the errors of the HTTP client, as it includes the token
func HideURL(err error) error {
	var urlErr *url.Error
	if errors.As(err, &urlErr) {
		return urlErr.Err
	}
	return err
}

// GetJson returns the body of a webservice response, or an error if the request failed or
// Moodle answered with an exception
func GetJson(URL string) ([]byte, error) {
	resp, err := HTTPClient.Get(URL)
	if err != nil {
		return nil, fmt.Errorf("error contacting AulaGlobal: %w", HideURL(err))
	}
	defer resp.Body.Close()

	jsonData, err := io.ReadAll(resp.Body)
	if err != nil {
		return nil, fmt.Errorf("error reading AulaGlobal response: %w", err)
	}
	if err := MoodleError(jsonData); err != nil {
		return nil, err
	}
	return jsonData, nil
}

// MoodleError returns the error described by a Moodle response, or nil if it isn't one.
// Moodle reports errors as a JSON object with an errorcode, using HTTP status 200
func MoodleError(body []byte) error {
	var parsed struct {
		Errorcode string `json:"errorcode"`
		Message   string `json:"message"` // used by the webservices
		Error     string `json:"error"`   // used by the file downloads
	}
	if json.Unmarshal(body, &parsed) != nil || parsed.Errorcode == "" {
		return nil
	}
	if parsed.Errorcode == "invalidtoken" {
		return ErrInvalidToken
	}
	return fmt.Errorf("AulaGlobal error %s: %s%s", parsed.Errorcode, parsed.Message, parsed.Error)
}
