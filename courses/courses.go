package courses

import (
	"encoding/json"
	"fmt"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/fatih/color"

	types "github.com/Astrak00/AGDownloader/types"
)

// minWordLength is the length of the shortest word used to search courses
const minWordLength = 4

// GetCourses obtains the courses, the localized name and ID, given a userID
// Returns a slice of courses
func GetCourses(token string, userID string, language int) (types.Courses, error) {
	fmt.Println("Fetching courses from AulaGlobal...")

	url := fmt.Sprintf(
		"https://%s%s?wstoken=%s&wsfunction=core_enrol_get_users_courses&userid=%s&moodlewsrestformat=json",
		types.Domain,
		types.Webservice,
		token,
		userID,
	)

	jsonData, err := types.GetJson(url)
	if err != nil {
		return nil, err
	}

	// Parse the json
	var userParsed types.WebUser
	err = json.Unmarshal(jsonData, &userParsed)
	if err != nil {
		return nil, err
	}

	// Get the names and IDs of the courses
	courses := make([]types.Course, 0, len(userParsed))
	for _, course := range userParsed {
		courseName := extractCourseNameByLanguage(course.Fullname, language)
		if !containsInvalidNames(courseName) {
			courses = append(courses, types.Course{Name: courseName, ID: strconv.Itoa(course.ID)})
		}
	}

	return prepareCourses(courses), nil
}

// GetCoursesByTimeline obtains all courses (current, past, and future) using the timeline classification API
// This API doesn't require a userID, only the wstoken
// Returns a slice of courses
func GetCoursesByTimeline(token string, language int) (types.Courses, error) {
	fmt.Println("Fetching all courses (current, past, and future) from AulaGlobal...")

	url := fmt.Sprintf(
		"https://%s%s?wstoken=%s&wsfunction=core_course_get_enrolled_courses_by_timeline_classification&classification=all&moodlewsrestformat=json",
		types.Domain,
		types.Webservice,
		token,
	)

	jsonData, err := types.GetJson(url)
	if err != nil {
		return nil, err
	}

	// Parse the json
	var timelineParsed types.TimelineCourses
	err = json.Unmarshal(jsonData, &timelineParsed)
	if err != nil {
		return nil, err
	}

	// Get the names and IDs of the courses
	courses := make([]types.Course, 0, len(timelineParsed.Courses))
	for _, course := range timelineParsed.Courses {
		courseName := extractCourseNameFromFullDisplay(course.Fullnamedisplay, language)
		if !containsInvalidNames(courseName) {
			courses = append(courses, types.Course{Name: courseName, ID: strconv.Itoa(course.ID)})
		}
	}

	return prepareCourses(courses), nil
}

// prepareCourses leaves the courses ready to be shown and selected
func prepareCourses(courses types.Courses) types.Courses {
	courses.MakeNamesUnique()
	courses.SortByName()
	color.Green("Number of courses found: %d\n", len(courses))
	return courses
}

// Check if the name of the course contains invalid names that should not be downloaded
func containsInvalidNames(name string) bool {
	invalidCourseNames := []string{
		"Convenio", "Delegación", "Secretaría",
		"Student Room", "Sala de Estudiantes", "Bachelor",
	}

	for _, invalidName := range invalidCourseNames {
		if strings.Contains(name, invalidName) {
			return true
		}
	}
	return false
}

// Get the names of the courses in Spanish and English
// This function localizes the names of the courses in Spanish and English
func extractCourseNameByLanguage(name string, lang int) string {
	// Define the first group of separators with priority.
	firstGroup := []string{"-1C", "-2C", "-1S", "-2S"}

	// Iterate over the first group to find the earliest separator.
	for _, sep := range firstGroup {
		if idx := strings.Index(name, sep); idx > 0 {
			if lang == 1 {
				return name[:idx+len(sep)]
			}
			return name[idx+len(sep):]
		}
	}

	// Define the second group of separators.
	secondGroup := []string{"Bachelor", "Student", "Convenio-Bilateral s"}

	// Iterate over the second group to find the earliest separator.
	for _, sep := range secondGroup {
		if idx := strings.Index(name, sep); idx != -1 {
			if lang == 1 {
				return name[:idx]
			}
			return name[idx:]
		}
	}

	// If no separators are found, return the original name.
	return name
}

// extractCourseNameFromFullDisplay extracts the course name from the fullnamedisplay field
// fullnamedisplay format: "Spanish Name YY/YY-#C English Name YY/YY-S#"
// Example: "Tecnología de Computadores 21/22-2C Computer Technology 21/22-S2"
// This function extracts just the course name without the year/semester info
func extractCourseNameFromFullDisplay(fullDisplay string, lang int) string {
	// Regex that indicates the end of course name and start of year/semester (e.g., " 21", " 22", etc.)
	re := regexp.MustCompile(` 2\d`)

	// Find the first occurrence of a year separator
	firstYearIdx := -1
	loc := re.FindStringIndex(fullDisplay)
	if loc != nil {
		firstYearIdx = loc[0]
	}

	// If no year separator found, return the original name
	if firstYearIdx == -1 {
		return fullDisplay
	}

	// Extract the part before the first year (Spanish name + year/semester + English name + year/semester)
	// Example: "Tecnología de Computadores 21/22-2CComputer Technology 21/22-S2"
	// We need to find the Spanish and English parts

	// Find all year positions to split Spanish and English sections
	spanishEnd := firstYearIdx

	// Look for the separator between Spanish and English
	// Pattern: Spanish Name YY/YY-#C English Name
	// The separator is typically "-#C" followed by a capital letter (start of English name)
	separatorPattern := []string{"-1C", "-2C", "-1S", "-2S"}
	englishStart := -1

	for _, sep := range separatorPattern {
		if idx := strings.Index(fullDisplay, sep); idx != -1 && idx < len(fullDisplay)-len(sep) {
			// Check if there's a capital letter or space after the separator
			afterSep := idx + len(sep)
			if afterSep < len(fullDisplay) {
				// English name starts after the separator
				englishStart = afterSep
				// spanishEnd = idx + len(sep)
				break
			}
		}
	}

	if englishStart == -1 {
		// Couldn't find the split, extract just the name before year
		courseName := strings.TrimSpace(fullDisplay[:spanishEnd])
		return courseName
	}

	// Extract Spanish or English name based on language preference
	if lang == 1 { // Spanish
		// Extract the part before the first year (which is the Spanish course name)
		spanishName := strings.TrimSpace(fullDisplay[:firstYearIdx])
		return spanishName
	} else { // English
		// Find where English name ends (before its year)
		englishPart := fullDisplay[englishStart:]
		englishEnd := -1
		loc := re.FindStringIndex(englishPart)
		if loc != nil {
			englishEnd = loc[0]
		}
		if englishEnd != -1 {
			return strings.TrimSpace(englishPart[:englishEnd])
		}
		return strings.TrimSpace(englishPart)
	}
}

// SelectCoursesInteractive returns the courses indicated by the user with --courses,
// or prompts for them if there are none
func SelectCoursesInteractive(language int, selectedCourses []string, courses types.Courses) []types.Course {
	if len(selectedCourses) == 0 {
		// Use our Bubble Tea-based checkboxes
		selected := checkboxesCourses("Select the courses you want to download", courses.GetCoursesName())
		return filterCourses(courses, func(i int) bool { return selected[i] })
	}
	return matchCourses(selectedCourses, courses)
}

var accentRemover = strings.NewReplacer("á", "a", "é", "e", "í", "i", "ó", "o", "ú", "u", "ü", "u")

// normalize allows to search ignoring the case and the accents
func normalize(text string) string {
	return accentRemover.Replace(strings.ToLower(text))
}

func filterCourses(courses types.Courses, keep func(index int) bool) []types.Course {
	filtered := make([]types.Course, 0, len(courses))
	for i, course := range courses {
		if keep(i) {
			filtered = append(filtered, course)
		}
	}
	return filtered
}

// matchCourses finds the courses by ID or name. Each text is first searched as a whole and, if no course has it,
// as a list of IDs and words separated by spaces
func matchCourses(searches []string, courses types.Courses) []types.Course {
	selected := make(map[int]bool)
	// An exact ID or name selects only that course, although other names contain it
	selectExact := func(text string) bool {
		i := slices.IndexFunc(courses, func(c types.Course) bool { return c.ID == text || c.Name == text })
		if i != -1 {
			selected[i] = true
		}
		return i != -1
	}
	// Selects the courses with the text in their name and returns if there were any
	selectContaining := func(text string) bool {
		found := false
		searchText := normalize(text)
		for i, course := range courses {
			if strings.Contains(normalize(course.Name), searchText) {
				selected[i] = true
				found = true
			}
		}
		return found
	}

	for _, text := range searches {
		text = strings.TrimSpace(text)
		if text == "" {
			continue
		}
		if strings.EqualFold(text, "all") {
			return courses
		}

		if selectExact(text) || selectContaining(text) {
			continue
		}
		for _, word := range strings.Fields(text) {
			// Words like "de" or "the" would select almost every course
			isLongEnough := utf8.RuneCountInString(word) >= minWordLength
			if !selectExact(word) && !(isLongEnough && selectContaining(word)) {
				color.Yellow("No course matches %q\n", word)
			}
		}
	}
	return filterCourses(courses, func(i int) bool { return selected[i] })
}
