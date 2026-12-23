package courses

import (
	"fmt"
	"os"
	"strings"

	"github.com/charmbracelet/bubbles/key"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
)

const (
	defaultHeight = 24 // Until the size of the terminal is known
	reservedLines = 8  // Lines used by everything but the courses
	minRows       = 3
)

// checkboxesCourses uses Bubble Tea to allow the user to interactively
// select items by pressing up/down to move and space to toggle selection.
// Returns the indexes of the selected items
func checkboxesCourses(label string, opts []string) map[int]bool {
	finalModel, err := tea.NewProgram(initialModel(label, opts)).Run()
	if err != nil {
		fmt.Println("Error running Bubble Tea program:", err)
		os.Exit(1)
	}

	m := finalModel.(model)
	if m.cancelled {
		os.Exit(0)
	}
	return m.selected
}

type model struct {
	label     string
	items     []string     // all course names
	visible   []int        // indexes of the items that match the filter
	cursor    int          // position in visible of the highlighted item
	top       int          // position in visible of the first item on the screen
	selected  map[int]bool // selected items by index
	filter    string
	filtering bool // the user is writing the filter
	done      bool // signals we've pressed Enter
	cancelled bool // signals we've pressed Quit
	width     int
	height    int
}

var keys = struct {
	Up, Down, PageUp, PageDown, Space, Enter, Quit, All, None, Filter, Clear key.Binding
}{
	Up:       key.NewBinding(key.WithKeys("up", "k")),
	Down:     key.NewBinding(key.WithKeys("down", "j")),
	PageUp:   key.NewBinding(key.WithKeys("pgup")),
	PageDown: key.NewBinding(key.WithKeys("pgdown")),
	Space:    key.NewBinding(key.WithKeys(" ")),
	Enter:    key.NewBinding(key.WithKeys("enter")),
	Quit:     key.NewBinding(key.WithKeys("q", "ctrl+c")),
	All:      key.NewBinding(key.WithKeys("*", "right")),
	None:     key.NewBinding(key.WithKeys("0", "left")),
	Filter:   key.NewBinding(key.WithKeys("/")),
	Clear:    key.NewBinding(key.WithKeys("esc")),
}

// initialModel sets up the model with defaults
func initialModel(label string, items []string) model {
	m := model{
		label:    label,
		items:    items,
		selected: make(map[int]bool),
		height:   defaultHeight,
	}
	m.setFilter("")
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
		if m.filtering && m.updateFilter(msg) {
			return m, nil
		}

		switch {
		case key.Matches(msg, keys.Up):
			m.moveCursor(-1)
		case key.Matches(msg, keys.Down):
			m.moveCursor(1)
		case key.Matches(msg, keys.PageUp):
			m.moveCursor(-m.rows())
		case key.Matches(msg, keys.PageDown):
			m.moveCursor(m.rows())
		case key.Matches(msg, keys.Space):
			if len(m.visible) > 0 {
				item := m.visible[m.cursor]
				m.selected[item] = !m.selected[item]
			}
		case key.Matches(msg, keys.All):
			m.selectVisible(true)
		case key.Matches(msg, keys.None):
			m.selectVisible(false)
		case key.Matches(msg, keys.Filter):
			m.filtering = true
		case key.Matches(msg, keys.Clear):
			m.setFilter("")
		case key.Matches(msg, keys.Enter):
			m.done = true
			return m, tea.Quit
		case key.Matches(msg, keys.Quit):
			m.cancelled = true
			return m, tea.Quit
		}

	case tea.WindowSizeMsg:
		m.width = msg.Width
		m.height = msg.Height
		m.moveCursor(0)
	}

	return m, nil
}

// updateFilter handles the keys pressed while writing the filter.
// Returns false if the key has to be handled as usual, like the arrows
func (m *model) updateFilter(msg tea.KeyMsg) bool {
	switch msg.Type {
	case tea.KeyRunes, tea.KeySpace:
		m.setFilter(m.filter + string(msg.Runes))
	case tea.KeyBackspace:
		if runes := []rune(m.filter); len(runes) > 0 {
			m.setFilter(string(runes[:len(runes)-1]))
		}
	case tea.KeyEnter:
		m.filtering = false
	case tea.KeyEsc:
		m.filtering = false
		m.setFilter("")
	default:
		return false
	}
	return true
}

func (m *model) setFilter(filter string) {
	m.filter = filter
	m.visible = nil
	for i, item := range m.items {
		if strings.Contains(normalize(item), normalize(filter)) {
			m.visible = append(m.visible, i)
		}
	}
	m.cursor, m.top = 0, 0
}

// selectVisible only changes the items that match the filter
func (m *model) selectVisible(selected bool) {
	for _, item := range m.visible {
		m.selected[item] = selected
	}
}

// moveCursor moves the highlighted item, scrolling the list to keep it on the screen
func (m *model) moveCursor(offset int) {
	m.cursor = max(min(m.cursor+offset, len(m.visible)-1), 0)
	m.top = min(m.top, m.cursor)
	m.top = max(m.top, m.cursor-m.rows()+1)
	// Don't leave empty lines at the end after enlarging the terminal
	m.top = max(min(m.top, len(m.visible)-m.rows()), 0)
}

// rows returns the number of items that fit in the terminal
func (m model) rows() int {
	return max(m.height-reservedLines, minRows)
}

func (m model) countSelected() int {
	count := 0
	for _, selected := range m.selected {
		if selected {
			count++
		}
	}
	return count
}

// View renders the UI each time Update is called.
func (m model) View() string {
	if m.done || m.cancelled {
		return ""
	}

	lines := []string{m.label, ""}

	end := min(m.top+m.rows(), len(m.visible))
	for position := m.top; position < end; position++ {
		item := m.visible[position]
		cursor := " "
		if position == m.cursor {
			cursor = ">" // highlight the current line
		}
		checked := " "
		if m.selected[item] {
			checked = "x"
		}
		// [ ] or [x], plus cursor arrow, plus the course name
		lines = append(lines, fmt.Sprintf("%s [%s] %s", cursor, checked, m.items[item]))
	}
	if len(m.visible) == 0 {
		lines = append(lines, "  No courses found")
	}

	status := fmt.Sprintf("%d selected", m.countSelected())
	if len(m.visible) > m.rows() {
		status += fmt.Sprintf(", showing %d-%d of %d", m.top+1, end, len(m.visible))
	}
	lines = append(lines, "", status)

	if m.filtering {
		lines = append(lines, "Search: "+m.filter+"█", "(enter to go back to the list, esc to clear the search)")
	} else {
		if m.filter != "" {
			lines = append(lines, "Search: "+m.filter+" (esc to clear)")
		}
		lines = append(lines,
			"(↑/↓ to move, space to toggle, enter to confirm, q to quit)",
			"(/ to search, */→ to select all, ←/0 to select none)")
	}

	if m.width > 0 {
		// A line longer than the terminal would take more than one row
		lineStyle := lipgloss.NewStyle().MaxWidth(m.width)
		for i := range lines {
			lines[i] = lineStyle.Render(lines[i])
		}
	}
	return strings.Join(lines, "\n")
}
