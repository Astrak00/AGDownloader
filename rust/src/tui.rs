//! Minimal terminal interface: colored messages, and views that are redrawn in place without using the whole screen

use std::io::{self, IsTerminal, Write, stdout};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::{cursor, execute, terminal};
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy)]
pub enum Color {
    Red = 31,
    Green = 32,
    Yellow = 33,
    Cyan = 36,
}

static USE_COLOR: LazyLock<bool> = LazyLock::new(|| {
    #[cfg(windows)]
    if !crossterm::ansi_support::supports_ansi() {
        return false;
    }
    stdout().is_terminal()
        && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
        && std::env::var_os("TERM").is_none_or(|term| term != "dumb")
});

static TRUE_COLOR: LazyLock<bool> =
    LazyLock::new(|| std::env::var("COLORTERM").is_ok_and(|value| value == "truecolor" || value == "24bit"));

/// Prints a message to stderr with the date, like the errors of the Go version
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        eprintln!("{} {}", chrono::Local::now().format("%Y/%m/%d %H:%M:%S"), format_args!($($arg)*))
    };
}

pub fn println_color(color: Color, text: &str) {
    if *USE_COLOR { println!("\x1b[{}m{text}\x1b[0m", color as u8) } else { println!("{text}") }
}

/// Colors a text with an RGB color, or the most similar one that the terminal supports
pub fn paint(rgb: u32, text: &str) -> String {
    if !*USE_COLOR || text.is_empty() {
        return text.to_string();
    }
    let [_, r, g, b] = rgb.to_be_bytes();
    if *TRUE_COLOR {
        return format!("\x1b[38;2;{r};{g};{b}m{text}\x1b[0m");
    }
    // The 256-color palette has a cube with 6 levels of each component
    let level = |c: u8| {
        if c < 48 {
            0
        } else if c < 115 {
            1
        } else {
            (c as u16 - 35) / 40
        }
    };
    format!("\x1b[38;5;{}m{text}\x1b[0m", 16 + 36 * level(r) + 6 * level(g) + level(b))
}

/// Cuts a line to the given width, keeping its colors
pub fn truncate(line: &str, width: usize) -> String {
    let mut result = String::with_capacity(line.len());
    let mut used = 0;
    let mut in_escape = false;
    for c in line.chars() {
        if in_escape || c == '\x1b' {
            in_escape = c != 'm';
            result.push(c);
            continue;
        }
        // The names given by AulaGlobal could include other control characters
        used += c.width().unwrap_or(width + 1);
        if used <= width {
            result.push(c);
        }
    }
    result
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Leaves the terminal as it was before drawing. Does nothing if there isn't any view
pub fn restore() {
    if ACTIVE.swap(false, Ordering::SeqCst) {
        let _ = execute!(stdout(), DisableBracketedPaste, cursor::Show);
        let _ = terminal::disable_raw_mode();
    }
}

/// View that is redrawn in place
pub struct Screen {
    height: usize, // Number of lines of the last view
}

impl Screen {
    pub fn open() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        ACTIVE.store(true, Ordering::SeqCst);
        execute!(stdout(), cursor::Hide)?;
        let _ = execute!(stdout(), EnableBracketedPaste); // Not supported by old Windows consoles
        Ok(Self { height: 0 })
    }

    pub fn draw(&mut self, view: &[String]) -> io::Result<()> {
        let (width, height) = size();
        // The first lines are hidden if there are more than the ones that fit
        let view = &view[view.len().saturating_sub(height)..];
        let mut output = String::from("\r");
        if self.height > 1 {
            output += &format!("\x1b[{}A", self.height.min(height) - 1);
        }
        for (i, line) in view.iter().enumerate() {
            if i > 0 {
                output += "\r\n";
            }
            output += &truncate(line, width);
            output += "\x1b[K";
        }
        output += if view.is_empty() { "\x1b[J" } else { "\r\x1b[J" };
        // Clearing below also clears the last line, as the cursor is at its start
        if let Some(last) = view.last() {
            output += &truncate(last, width);
        }
        self.height = view.len();
        let mut out = stdout().lock();
        out.write_all(output.as_bytes())?;
        out.flush()
    }

    /// Draws the last view, leaving the cursor below it
    pub fn close(mut self, view: &[String]) -> io::Result<()> {
        self.draw(view)?;
        restore();
        if !view.is_empty() {
            println!();
        }
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        restore();
    }
}

/// Returns the columns and rows of the terminal
pub fn size() -> (usize, usize) {
    match terminal::size() {
        Ok((width, height)) if width > 0 && height > 0 => (width.into(), height.into()),
        _ => (80, 24),
    }
}

/// Windows also reports when the keys are released
pub fn read_event() -> io::Result<Event> {
    loop {
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Release => {}
            event => return Ok(event),
        }
    }
}

pub fn is_ctrl(key: &KeyEvent, c: char) -> bool {
    key.code == KeyCode::Char(c) && key.modifiers.contains(KeyModifiers::CONTROL)
}

/// Returns the character if the key writes one
pub fn typed_char(key: &KeyEvent) -> Option<char> {
    match key.code {
        // AltGr is reported as Ctrl+Alt on Windows
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) => {
            Some(c)
        }
        _ => None,
    }
}

/// Text field of a form
pub struct TextInput {
    value: Vec<char>,
    position: usize,
    placeholder: &'static str,
    limit: usize,
    width: usize,
}

impl TextInput {
    pub fn new(value: &str, placeholder: &'static str, limit: usize, width: usize) -> Self {
        let value: Vec<char> = value.chars().collect();
        Self { position: value.len(), value, placeholder, limit, width }
    }

    pub fn value(&self) -> String {
        self.value.iter().collect()
    }

    pub fn insert(&mut self, text: &str) {
        for c in text.chars() {
            if self.value.len() >= self.limit {
                break;
            }
            let c = if c.is_whitespace() { ' ' } else { c };
            if !c.is_control() {
                self.value.insert(self.position, c);
                self.position += 1;
            }
        }
    }

    fn handle_key(&mut self, key: &KeyEvent) {
        let ctrl = |c| is_ctrl(key, c);
        if key.code == KeyCode::Backspace || ctrl('h') {
            if self.position > 0 {
                self.position -= 1;
                self.value.remove(self.position);
            }
        } else if key.code == KeyCode::Delete {
            if self.position < self.value.len() {
                self.value.remove(self.position);
            }
        } else if key.code == KeyCode::Left || ctrl('b') {
            self.position = self.position.saturating_sub(1);
        } else if key.code == KeyCode::Right || ctrl('f') {
            self.position = (self.position + 1).min(self.value.len());
        } else if key.code == KeyCode::Home || ctrl('a') {
            self.position = 0;
        } else if key.code == KeyCode::End || ctrl('e') {
            self.position = self.value.len();
        } else if ctrl('k') {
            self.value.truncate(self.position);
        } else if ctrl('u') {
            self.value.drain(..self.position);
            self.position = 0;
        } else if ctrl('w') {
            let before = &self.value[..self.position];
            let end = before.iter().rposition(|c| *c != ' ').map_or(0, |i| i + 1);
            let start = before[..end].iter().rposition(|c| *c == ' ').map_or(0, |i| i + 1);
            self.value.drain(start..self.position);
            self.position = start;
        } else if let Some(c) = typed_char(key) {
            self.insert(c.encode_utf8(&mut [0; 4]));
        }
    }

    /// Always uses one more column than the width, for the cursor
    fn view(&self, focused: bool) -> String {
        let text: Vec<char> = if self.value.is_empty() { self.placeholder.chars().collect() } else { self.value.clone() };
        let start = self.position.saturating_sub(self.width);
        let mut view = String::new();
        for i in start..=start + self.width {
            let c = text.get(i).copied().unwrap_or(' ');
            if focused && i == self.position {
                view += &format!("\x1b[7m{c}\x1b[0m");
            } else if self.value.is_empty() {
                view += &paint(0x585858, &c.to_string());
            } else {
                view.push(c);
            }
        }
        view
    }
}

/// Lets the user fill the inputs. Returns false if it was cancelled
pub fn run_form(
    inputs: &mut [TextInput],
    mut focused: usize,
    clear: bool,
    view: impl Fn(&[String]) -> Vec<String>,
) -> io::Result<bool> {
    let render = |inputs: &[TextInput], focused: usize| {
        let fields: Vec<String> = inputs.iter().enumerate().map(|(i, input)| input.view(i == focused)).collect();
        view(&fields)
    };
    let mut screen = Screen::open()?;
    let accepted = loop {
        screen.draw(&render(inputs, focused))?;
        match read_event()? {
            Event::Paste(text) => inputs[focused].insert(&text),
            Event::Key(key) => {
                if key.code == KeyCode::Enter {
                    if focused == inputs.len() - 1 {
                        break true;
                    }
                    focused += 1;
                } else if key.code == KeyCode::Esc || is_ctrl(&key, 'c') || is_ctrl(&key, 'd') {
                    break false;
                } else if key.code == KeyCode::BackTab || is_ctrl(&key, 'p') {
                    focused = (focused + inputs.len() - 1) % inputs.len();
                } else if key.code == KeyCode::Tab || is_ctrl(&key, 'n') {
                    focused = (focused + 1) % inputs.len();
                } else {
                    inputs[focused].handle_key(&key);
                }
            }
            _ => {}
        }
    };
    let last_view = if clear { Vec::new() } else { render(inputs, usize::MAX) };
    screen.close(&last_view)?;
    Ok(accepted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_ignores_colors() {
        assert_eq!(truncate("\x1b[31mabcdef\x1b[0m", 3), "\x1b[31mabc\x1b[0m");
        assert_eq!(truncate("日本語", 4), "日本");
        assert_eq!(truncate("Cálculo", 80), "Cálculo");
    }

    #[test]
    fn text_input() {
        let press = |input: &mut TextInput, code, modifiers| input.handle_key(&KeyEvent::new(code, modifiers));
        let mut input = TextInput::new("", "", 8, 8);
        input.insert("ab\ncdefghij");
        assert_eq!(input.value(), "ab cdefg", "the limit is applied to pasted text");
        press(&mut input, KeyCode::Backspace, KeyModifiers::NONE);
        press(&mut input, KeyCode::Char('w'), KeyModifiers::CONTROL);
        assert_eq!(input.value(), "ab ");
        press(&mut input, KeyCode::Home, KeyModifiers::NONE);
        press(&mut input, KeyCode::Char('X'), KeyModifiers::SHIFT);
        press(&mut input, KeyCode::Delete, KeyModifiers::NONE);
        assert_eq!(input.value(), "Xb ");
    }
}
