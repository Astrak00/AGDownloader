package webui

import (
	"fmt"
	"html"
	"log"
	"net"
	"net/http"

	"github.com/Astrak00/AGDownloader/types"
)

var courseList []types.Course

func ShowCourseWeb(courses []types.Course) []types.Course {
	courseList = courses

	// Handle the main page (the form) and the submission endpoint.
	http.HandleFunc("/", formHandler)
	// http.HandleFunc("/submit", submitHandler)

	// Start the server and wait for the form submission.
	selectedCourses := make(chan []string)
	http.HandleFunc("/submit", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			http.Redirect(w, r, "/", http.StatusSeeOther)
			return
		}

		// Parse the form values.
		if err := r.ParseForm(); err != nil {
			http.Error(w, "Error parsing form", http.StatusBadRequest)
			return
		}

		// Get the list of selected courses.
		selected := r.Form["courses"]
		selectedCourses <- selected

		w.Header().Set("Content-Type", "text/html")

		correctResponseByte := []byte(correctResponseHTML)
		w.Write(correctResponseByte)

	})

	// Only accept connections from this computer
	listener, err := net.Listen("tcp", "localhost:8888")
	if err != nil {
		log.Fatalf("Error starting the web interface: %v\n", err)
	}
	go http.Serve(listener, nil)
	openBrowser("http://localhost:8888")

	// Wait for the selected courses.
	selected := <-selectedCourses
	var selectedCourseList []types.Course
	for _, courseName := range selected {
		for _, course := range courseList {
			if course.Name == courseName {
				selectedCourseList = append(selectedCourseList, course)
				break
			}
		}
	}
	return selectedCourseList
}

// formHandler serves the HTML form with checkboxes for each letter.
func formHandler(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "text/html")
	courseSelectorHTMLByte := []byte(courseSelectorHTMLStart)
	w.Write(courseSelectorHTMLByte)

	// Loop through the letters A-Z to create a checkbox for each.
	for _, course := range courseList {
		name := html.EscapeString(course.Name)
		fmt.Fprintf(w, ` <label class="course-option" for="course%s">
                <input type="checkbox" id="course%s" name="courses" value="%s" class="hidden-checkbox">
                <div class="checkmark">✓</div>
                <div class="course-title">%s</div>
            </label>`, course.ID, course.ID, name, name)
	}

	courseSelectorHTMLByte = []byte(courseSelectorHTMLEnd)
	w.Write(courseSelectorHTMLByte)
}
