//! List that allows to select the courses with the keyboard

use std::io;

use crossterm::event::{Event, KeyCode, KeyEvent};

use crate::courses::normalize;
use crate::tui::{self, Screen, is_ctrl, typed_char};

const RESERVED_LINES: usize = 8; // Lines used by everything but the courses
const MIN_ROWS: usize = 3;

#[derive(PartialEq, Debug)]
enum Status {
    Active,
    Done,
    Cancelled,
}

struct Selector<'a> {
    label: &'a str,
    items: &'a [&'a str],
    visible: Vec<usize>, // Indexes of the items that match the filter
    cursor: usize,       // Position in visible of the highlighted item
    top: usize,          // Position in visible of the first item on the screen
    selected: Vec<bool>,
    filter: String,
    filtering: bool, // The user is writing the filter
    height: usize,
    status: Status,
}

/// Returns which items were selected, or None if the user cancelled
pub fn select(label: &str, items: &[&str]) -> io::Result<Option<Vec<bool>>> {
    let mut selector = Selector::new(label, items, tui::size().1);
    let mut screen = Screen::open()?;
    while selector.status == Status::Active {
        screen.draw(&selector.view())?;
        match tui::read_event()? {
            Event::Key(key) => selector.handle_key(&key),
            Event::Paste(text) if selector.filtering => selector.set_filter(format!("{}{text}", selector.filter)),
            Event::Resize(_, height) => {
                selector.height = height.into();
                selector.move_cursor(0);
            }
            _ => {}
        }
    }
    screen.close(&[])?;
    Ok((selector.status == Status::Done).then_some(selector.selected))
}

impl<'a> Selector<'a> {
    fn new(label: &'a str, items: &'a [&'a str], height: usize) -> Self {
        let mut selector = Self {
            label,
            items,
            visible: Vec::new(),
            cursor: 0,
            top: 0,
            selected: vec![false; items.len()],
            filter: String::new(),
            filtering: false,
            height,
            status: Status::Active,
        };
        selector.set_filter(String::new());
        selector
    }

    fn handle_key(&mut self, key: &KeyEvent) {
        if is_ctrl(key, 'c') {
            self.status = Status::Cancelled;
            return;
        }
        if self.filtering && self.update_filter(key) {
            return;
        }
        let rows = self.rows() as isize;
        match key.code {
            KeyCode::Up => self.move_cursor(-1),
            KeyCode::Down => self.move_cursor(1),
            KeyCode::PageUp => self.move_cursor(-rows),
            KeyCode::PageDown => self.move_cursor(rows),
            KeyCode::Right => self.select_visible(true),
            KeyCode::Left => self.select_visible(false),
            KeyCode::Esc => self.set_filter(String::new()),
            KeyCode::Enter => self.status = Status::Done,
            _ => match typed_char(key) {
                Some('k') => self.move_cursor(-1),
                Some('j') => self.move_cursor(1),
                Some(' ') => {
                    if let Some(&item) = self.visible.get(self.cursor) {
                        self.selected[item] = !self.selected[item];
                    }
                }
                Some('*') => self.select_visible(true),
                Some('0') => self.select_visible(false),
                Some('/') => self.filtering = true,
                Some('q') => self.status = Status::Cancelled,
                _ => {}
            },
        }
    }

    /// Handles the keys pressed while writing the filter.
    /// Returns false if the key has to be handled as usual, like the arrows
    fn update_filter(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Backspace => {
                let mut filter = self.filter.clone();
                filter.pop();
                self.set_filter(filter);
            }
            KeyCode::Enter => self.filtering = false,
            KeyCode::Esc => {
                self.filtering = false;
                self.set_filter(String::new());
            }
            _ => match typed_char(key) {
                Some(c) => self.set_filter(format!("{}{c}", self.filter)),
                None => return false,
            },
        }
        true
    }

    fn set_filter(&mut self, filter: String) {
        let search = normalize(&filter);
        self.visible = (0..self.items.len()).filter(|i| normalize(self.items[*i]).contains(&search)).collect();
        self.filter = filter;
        (self.cursor, self.top) = (0, 0);
    }

    /// Only changes the items that match the filter
    fn select_visible(&mut self, selected: bool) {
        for item in &self.visible {
            self.selected[*item] = selected;
        }
    }

    /// Moves the highlighted item, scrolling the list to keep it on the screen
    fn move_cursor(&mut self, offset: isize) {
        let rows = self.rows();
        self.cursor = self.cursor.saturating_add_signed(offset).min(self.visible.len().saturating_sub(1));
        self.top = self.top.min(self.cursor).max((self.cursor + 1).saturating_sub(rows));
        // Don't leave empty lines at the end after enlarging the terminal
        self.top = self.top.min(self.visible.len().saturating_sub(rows));
    }

    /// Returns the number of items that fit in the terminal
    fn rows(&self) -> usize {
        self.height.saturating_sub(RESERVED_LINES).max(MIN_ROWS)
    }

    fn view(&self) -> Vec<String> {
        let mut lines = vec![self.label.to_string(), String::new()];

        let end = (self.top + self.rows()).min(self.visible.len());
        for position in self.top..end {
            let item = self.visible[position];
            let cursor = if position == self.cursor { '>' } else { ' ' };
            let checked = if self.selected[item] { 'x' } else { ' ' };
            lines.push(format!("{cursor} [{checked}] {}", self.items[item]));
        }
        if self.visible.is_empty() {
            lines.push("  No courses found".into());
        }

        let mut status = format!("{} selected", self.selected.iter().filter(|selected| **selected).count());
        if self.visible.len() > self.rows() {
            status += &format!(", showing {}-{end} of {}", self.top + 1, self.visible.len());
        }
        lines.extend([String::new(), status]);

        if self.filtering {
            lines.push(format!("Search: {}█", self.filter));
            lines.push("(enter to go back to the list, esc to clear the search)".into());
        } else {
            if !self.filter.is_empty() {
                lines.push(format!("Search: {} (esc to clear)", self.filter));
            }
            lines.push("(↑/↓ to move, space to toggle, enter to confirm, q to quit)".into());
            lines.push("(/ to search, */→ to select all, ←/0 to select none)".into());
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn press(selector: &mut Selector, codes: &[KeyCode]) {
        for code in codes {
            selector.handle_key(&KeyEvent::new(*code, KeyModifiers::NONE));
        }
    }

    fn write(selector: &mut Selector, text: &str) {
        press(selector, &text.chars().map(KeyCode::Char).collect::<Vec<_>>());
    }

    #[test]
    fn the_cursor_is_always_shown_and_the_view_fits_in_the_terminal() {
        let names: Vec<String> = (0..77).map(|i| format!("Course {i} ")).collect();
        let items: Vec<&str> = names.iter().map(String::as_str).collect();
        const HEIGHT: usize = 20;
        let mut selector = Selector::new("Select", &items, HEIGHT);
        let check = |selector: &Selector| {
            let view = selector.view();
            assert!(view.contains(&format!("> [ ] Course {} ", selector.cursor)), "{view:?}");
            assert!(view.len() <= HEIGHT);
        };
        for _ in &items {
            check(&selector);
            press(&mut selector, &[KeyCode::Down]);
        }
        assert_eq!(selector.cursor, items.len() - 1);
        for _ in &items {
            press(&mut selector, &[KeyCode::Up]);
            check(&selector);
        }
        press(&mut selector, &[KeyCode::PageDown]);
        assert_eq!(selector.cursor, HEIGHT - RESERVED_LINES);
        write(&mut selector, "/7");
        assert!(selector.view().len() <= HEIGHT);
    }

    #[test]
    fn search() {
        let items = ["Redes", "Cálculo", "Ampliación de cálculo", "Física"];
        let mut selector = Selector::new("Select", &items, 24);

        // The shortcuts must be written in the search instead of executed
        write(&mut selector, "/qk0 *");
        assert_eq!((selector.filter.as_str(), &selector.status), ("qk0 *", &Status::Active));
        write(&mut selector, " ");
        press(&mut selector, &[KeyCode::Enter]);
        write(&mut selector, " "); // Nothing is found, so there is nothing to select
        press(&mut selector, &[KeyCode::Esc]);

        write(&mut selector, "/calcx");
        press(&mut selector, &[KeyCode::Backspace, KeyCode::Enter]);
        assert_eq!(selector.visible, [1, 2]);
        write(&mut selector, "*");
        press(&mut selector, &[KeyCode::Down, KeyCode::Char(' '), KeyCode::Esc, KeyCode::Enter]);
        assert_eq!(selector.status, Status::Done);
        assert_eq!(selector.selected, [false, true, false, false]);
    }
}
