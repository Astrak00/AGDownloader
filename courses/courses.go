package courses

import (
	"encoding/json"
	"fmt"
	"os"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/charmbracelet/bubbles/key"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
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
		selected := checkboxesCourses("Select the courses you want to download\n", courses.GetCoursesName())
		return filterCourses(courses, func(i int) bool { return selected[i] })
	}
	return matchCourses(selectedCourses, courses)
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
		lowerText := strings.ToLower(text)
		for i, course := range courses {
			if strings.Contains(strings.ToLower(course.Name), lowerText) {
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

// checkboxesCourses uses Bubble Tea to allow the user to interactively
// select items by pressing up/down to move and space to toggle selection.
func checkboxesCourses(label string, opts []string) map[int]bool {
	m := initialModel(label, opts)

	// Run the Bubble Tea program
	p := tea.NewProgram(m)
	finalModel, err := p.Run()
	if err != nil {
		fmt.Println("Error running Bubble Tea program:", err)
		os.Exit(1)
	}

	// Extract the selected items
	if mFinal, ok := finalModel.(model); ok {
		if mFinal.cancelled {
			os.Exit(0)
		}
		return mFinal.selected
	}
	return nil
}

// ----------------------------------------------------
// Below is a minimal Bubble Tea model for multi-select
// ----------------------------------------------------
type model struct {
	label     string
	cursor    int          // which item is currently highlighted
	items     []string     // all course names
	selected  map[int]bool // track selected items by index
	done      bool         // signals we've pressed Enter
	cancelled bool         // signals we've pressed Quit
	viewport  viewport.Model
	keymap    keymap
}

// Define key bindings we care about
type keymap struct {
	Up    key.Binding
	Down  key.Binding
	Space key.Binding
	Enter key.Binding
	Quit  key.Binding
	All   key.Binding
	None  key.Binding
}

// initialModel sets up the model with defaults
func initialModel(label string, items []string) model {
	m := model{
		label:    label,
		items:    items,
		selected: make(map[int]bool),
		cursor:   0,
		keymap: keymap{
			Up: key.NewBinding(
				key.WithKeys("up", "k"),
				key.WithHelp("↑/k", "move up"),
			),
			Down: key.NewBinding(
				key.WithKeys("down", "j"),
				key.WithHelp("↓/j", "move down"),
			),
			Space: key.NewBinding(
				key.WithKeys(" "),
				key.WithHelp("space", "toggle selection"),
			),
			Enter: key.NewBinding(
				key.WithKeys("enter"),
				key.WithHelp("enter", "confirm selection"),
			),
			Quit: key.NewBinding(
				key.WithKeys("q", "ctrl+c"),
				key.WithHelp("q/ctrl+c", "quit"),
			),
			All: key.NewBinding(
				key.WithKeys("*", "right"),
				key.WithHelp("*", "select all"),
			),
			None: key.NewBinding(
				key.WithKeys("0", "left"),
				key.WithHelp("0", "select none"),
			),
		},
	}

	m.viewport = viewport.New(0, 0)
	return m
}

// Init is called when the program starts. We don't need to do anything here.
func (m model) Init() tea.Cmd {
	return nil
}

// Update handles incoming messages (keypresses, window size changes, etc.)
func (m model) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch msg := msg.(type) {

	case tea.KeyMsg:
		switch {
		// Move cursor up
		case key.Matches(msg, m.keymap.Up):
			if m.cursor > 0 {
				m.cursor--
			}
		// Move cursor down
		case key.Matches(msg, m.keymap.Down):
			if m.cursor < len(m.items)-1 {
				m.cursor++
			}
		// Toggle selection
		case key.Matches(msg, m.keymap.Space):
			m.selected[m.cursor] = !m.selected[m.cursor]
		// Confirm (Enter) -> exit
		case key.Matches(msg, m.keymap.Enter):
			m.done = true
			return m, tea.Quit
		// Quit
		case key.Matches(msg, m.keymap.Quit):
			m.cancelled = true
			return m, tea.Quit

		case key.Matches(msg, m.keymap.All):
			for i := range m.items {
				m.selected[i] = true
			}
		case key.Matches(msg, m.keymap.None):
			for i := range m.items {
				m.selected[i] = false
			}
		}

	case tea.WindowSizeMsg:
		// If the window resizes, update viewport size
		m.viewport.Width = msg.Width
		m.viewport.Height = msg.Height
	}

	return m, nil
}

// View renders the UI each time Update is called.
func (m model) View() string {
	if m.done {
		// Once done, just return. Program will quit, returning to checkboxesCourses.
		return ""
	}

	s := m.label + "\n"

	for i, choice := range m.items {
		cursor := " " // no cursor
		if m.cursor == i {
			cursor = ">" // highlight the current line
		}

		checked := " " // not selected
		if m.selected[i] {
			checked = "x"
		}

		// [ ] or [x], plus cursor arrow, plus the course name
		s += fmt.Sprintf("%s [%s] %s\n", cursor, checked, choice)
	}
	s += "\n(↑/↓ or k/j to navigate, space to toggle, enter to confirm, q to quit)\n(*/→ to select all, ←/0 to select none)"
	return s
}
