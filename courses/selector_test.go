package courses

import (
	"fmt"
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
)

func press(t *testing.T, m model, pressed ...string) model {
	t.Helper()
	special := map[string]tea.KeyType{
		"up": tea.KeyUp, "down": tea.KeyDown, "pgdown": tea.KeyPgDown, "enter": tea.KeyEnter,
		"esc": tea.KeyEsc, "backspace": tea.KeyBackspace,
	}
	for _, k := range pressed {
		msg := tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune(k)}
		if keyType, ok := special[k]; ok {
			msg = tea.KeyMsg{Type: keyType}
		} else if k == " " {
			msg.Type = tea.KeySpace
		}
		updated, _ := m.Update(msg)
		m = updated.(model)
	}
	return m
}

func TestSelectorAlwaysShowsTheCursorAndFitsInTheTerminal(t *testing.T) {
	items := make([]string, 77)
	for i := range items {
		items[i] = fmt.Sprintf("Course %d %s", i, strings.Repeat("long name ", 20))
	}
	const width, height = 60, 20
	updated, _ := initialModel("Select", items).Update(tea.WindowSizeMsg{Width: width, Height: height})
	m := updated.(model)

	check := func() {
		t.Helper()
		view := m.View()
		if !strings.Contains(view, fmt.Sprintf("> [ ] Course %d ", m.cursor)) {
			t.Fatalf("course %d is not on the screen:\n%s", m.cursor, view)
		}
		if lipgloss.Height(view) > height || lipgloss.Width(view) > width {
			t.Fatalf("view is %dx%d", lipgloss.Width(view), lipgloss.Height(view))
		}
	}
	for range items {
		check()
		m = press(t, m, "down")
	}
	if m.cursor != len(items)-1 {
		t.Fatalf("cursor = %d, want the last course", m.cursor)
	}
	for range items {
		m = press(t, m, "up")
		check()
	}
	m = press(t, m, "pgdown", "/", "7")
	if view := m.View(); lipgloss.Height(view) > height {
		t.Fatalf("view has %d lines while searching", lipgloss.Height(view))
	}
}

func TestSelectorSearch(t *testing.T) {
	m := initialModel("Select", []string{"Redes", "Cálculo", "Ampliación de cálculo", "Física"})

	// The shortcuts must be written in the search instead of executed
	m = press(t, m, "/", "q", "k", "0", " ", "*")
	if m.cancelled || m.filter != "qk0 *" {
		t.Fatalf("filter = %q, cancelled = %t", m.filter, m.cancelled)
	}
	m = press(t, m, " ", "enter") // Nothing is found, so there is nothing to select
	m = press(t, m, " ", "esc")

	m = press(t, m, "/", "c", "a", "l", "c", "x", "backspace", "enter")
	if m.done || len(m.visible) != 2 {
		t.Fatalf("visible = %v, done = %t", m.visible, m.done)
	}
	m = press(t, m, "*", "down", " ", "esc", "enter")
	if !m.done || !m.selected[1] || m.countSelected() != 1 {
		t.Fatalf("selected = %v, done = %t, want only course 1", m.selected, m.done)
	}
}
