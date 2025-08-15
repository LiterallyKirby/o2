use crossterm::terminal::{enable_raw_mode, disable_raw_mode};
use crossterm::execute;
use crossterm::cursor::MoveTo;
use crossterm::cursor::SetCursorStyle;
use crossterm::style::Print;
use crossterm::terminal::{Clear, ClearType, size};
use std::io::{self, stdout, Write};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::collections::HashMap;

static IDS: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub key: KeyCode,
    pub modifiers: KeyModifiers,
}

#[derive(Debug, Clone)]
pub enum EditorEvent {
    KeyPress { key: KeyCode, modifiers: KeyModifiers },
    BufferChanged { buffer_id: u32 },
    BufferCreated { buffer_id: u32 },
    BufferSwitched { from: u32, to: u32 },
    CursorMoved { buffer_id: u32, old_pos: (usize, usize), new_pos: (usize, usize) },
    TextInserted { buffer_id: u32, pos: (usize, usize), text: String },
    TextDeleted { buffer_id: u32, pos: (usize, usize), text: String },
    Render,
    PreRender,
    PostRender,
    ShortcutAdded { shortcut: Shortcut, command: Command },
    ShortcutRemoved { shortcut: Shortcut },
}

#[derive(Debug, Clone)]
pub enum Command {
    InsertChar(char),
    NewLine,
    DeleteChar,
    MoveCursor { x: isize, y: isize },
    SwitchBuffer(usize),
    CreateBuffer,
    CloseBuffer(u32),
    SaveBuffer(u32),
    Quit,
    Custom { name: String, data: HashMap<String, String> },
    AddShortcut { shortcut: Shortcut, command: Box<Command> },
    RemoveShortcut { shortcut: Shortcut },
}

// Plugin trait that plugins must implement
pub trait Plugin: Send + Sync {
    fn name(&self) -> &str;
    fn init(&mut self, event_bus: &mut EventBus) -> Result<(), Box<dyn std::error::Error>>;
    fn handle_event(&mut self, event: &EditorEvent, context: &mut EditorContext) -> Vec<Command>;
    fn cleanup(&mut self) {}
}

// Context passed to plugins containing editor state
pub struct EditorContext {
    pub buffer_manager: BufferManager,
    pub cursor_visible: bool,
    pub status_line: String,
    pub plugin_data: HashMap<String, HashMap<String, String>>, // plugin_name -> key -> value
    pub shortcuts: HashMap<Shortcut, Command>,
}

impl EditorContext {
    fn new(buffer_manager: BufferManager) -> Self {
        Self {
            buffer_manager,
            cursor_visible: true,
            status_line: String::new(),
            plugin_data: HashMap::new(),
            shortcuts: HashMap::new(),
        }
    }

    pub fn get_plugin_data(&self, plugin_name: &str, key: &str) -> Option<&String> {
        self.plugin_data.get(plugin_name)?.get(key)
    }

    pub fn set_plugin_data(&mut self, plugin_name: String, key: String, value: String) {
        self.plugin_data.entry(plugin_name).or_default().insert(key, value);
    }

    // Shortcut management methods for plugins
    pub fn add_shortcut(&mut self, shortcut: Shortcut, command: Command) {
        self.shortcuts.insert(shortcut, command);
    }

    pub fn remove_shortcut(&mut self, shortcut: &Shortcut) -> Option<Command> {
        self.shortcuts.remove(shortcut)
    }

    pub fn get_shortcut(&self, shortcut: &Shortcut) -> Option<&Command> {
        self.shortcuts.get(shortcut)
    }

    pub fn list_shortcuts(&self) -> Vec<(&Shortcut, &Command)> {
        self.shortcuts.iter().collect()
    }

    pub fn clear_shortcuts(&mut self) {
        self.shortcuts.clear();
    }
}

type EventHandler = Box<dyn Fn(&EditorEvent, &mut EditorContext) -> Vec<Command> + Send + Sync>;

pub struct EventBus {
    handlers: Vec<EventHandler>,
    plugins: Vec<Box<dyn Plugin>>,
}

impl EventBus {
    fn new() -> Self {
        Self {
            handlers: Vec::new(),
            plugins: Vec::new(),
        }
    }

    fn subscribe(&mut self, handler: EventHandler) {
        self.handlers.push(handler);
    }

    fn add_plugin(&mut self, mut plugin: Box<dyn Plugin>) -> Result<(), Box<dyn std::error::Error>> {
        plugin.init(self)?;
        self.plugins.push(plugin);
        Ok(())
    }

    fn emit(&mut self, event: EditorEvent, context: &mut EditorContext) -> Vec<Command> {
        let mut commands = Vec::new();

        // Let plugins handle the event first
        for plugin in &mut self.plugins {
            let plugin_commands = plugin.handle_event(&event, context);
            commands.extend(plugin_commands);
        }

        // Then let regular handlers handle it
        for handler in &self.handlers {
            let handler_commands = handler(&event, context);
            commands.extend(handler_commands);
        }

        commands
    }
}

pub struct BufferManager {
    pub buffers: Vec<TextBuffer>,
    pub current_index: usize,
}

pub struct TextBuffer {
    pub lines: Vec<String>,
    pub id: u32,
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub file_path: Option<String>,
    pub modified: bool,
}

impl BufferManager {
    fn new() -> Self {
        let mut buffers = Vec::new();
        buffers.push(TextBuffer::new());

        Self {
            buffers,
            current_index: 0,
        }
    }

    pub fn current_buffer(&mut self) -> &mut TextBuffer {
        &mut self.buffers[self.current_index]
    }

    pub fn current_buffer_immutable(&self) -> &TextBuffer {
        &self.buffers[self.current_index]
    }

    pub fn add_buffer(&mut self) -> u32 {
        let buffer = TextBuffer::new();
        let id = buffer.id;
        self.buffers.push(buffer);
        self.current_index = self.buffers.len() - 1;
        id
    }

    pub fn switch_buffer(&mut self, index: usize) -> Option<(u32, u32)> {
        if index < self.buffers.len() {
            let old_id = self.buffers[self.current_index].id;
            self.current_index = index;
            let new_id = self.buffers[self.current_index].id;
            Some((old_id, new_id))
        } else {
            None
        }
    }

    pub fn close_buffer(&mut self, buffer_id: u32) -> bool {
        if let Some(pos) = self.buffers.iter().position(|b| b.id == buffer_id) {
            if self.buffers.len() > 1 {
                self.buffers.remove(pos);
                if self.current_index >= pos && self.current_index > 0 {
                    self.current_index -= 1;
                }
                return true;
            }
        }
        false
    }

    pub fn buffer_count(&self) -> usize {
        self.buffers.len()
    }

    pub fn get_buffer_by_id(&mut self, id: u32) -> Option<&mut TextBuffer> {
        self.buffers.iter_mut().find(|b| b.id == id)
    }
}

impl TextBuffer {
    fn new() -> Self {
        let id = IDS.fetch_add(1, Ordering::SeqCst);
        Self {
            id,
            lines: vec![String::new()],
            cursor_x: 0,
            cursor_y: 0,
            file_path: None,
            modified: false,
        }
    }

    pub fn insert(&mut self, c: char) -> (usize, usize) {
        if self.cursor_y >= self.lines.len() {
            self.lines.push(String::new());
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.lines[self.cursor_y].insert(self.cursor_x, c);
        self.cursor_x += 1;
        self.modified = true;
        pos
    }

    pub fn delete_char(&mut self) -> Option<((usize, usize), String)> {
        let mut deleted_text = String::new();
        let pos = if self.cursor_x > 0 {
            let pos = (self.cursor_x - 1, self.cursor_y);
            deleted_text.push(self.lines[self.cursor_y].remove(self.cursor_x - 1));
            self.cursor_x -= 1;
            self.modified = true;
            Some(pos)
        } else if self.cursor_y > 0 {
            let current_line = self.lines.remove(self.cursor_y);
            deleted_text = "\n".to_string() + &current_line;
            self.cursor_y -= 1;
            let pos = (self.lines[self.cursor_y].len(), self.cursor_y);
            self.cursor_x = self.lines[self.cursor_y].len();
            self.lines[self.cursor_y].push_str(&current_line);
            self.modified = true;
            Some(pos)
        } else {
            None
        };

        if let Some(p) = pos {
            Some((p, deleted_text))
        } else {
            None
        }
    }

    pub fn move_cursor(&mut self, dx: isize, dy: isize) -> ((usize, usize), (usize, usize)) {
        let old_pos = (self.cursor_x, self.cursor_y);

        if dy != 0 {
            let new_y = (self.cursor_y as isize + dy).clamp(0, (self.lines.len() - 1) as isize) as usize;
            self.cursor_y = new_y;
            self.cursor_x = self.cursor_x.min(self.lines[self.cursor_y].len());
        }

        if dx != 0 {
            let new_x = (self.cursor_x as isize + dx).max(0) as usize;
            self.cursor_x = new_x.min(self.lines[self.cursor_y].len());
        }

        (old_pos, (self.cursor_x, self.cursor_y))
    }

    pub fn at_end_of_line(&self) -> bool {
        self.cursor_y < self.lines.len() &&
        self.cursor_x >= self.lines[self.cursor_y].chars().count()
    }
}

// Example plugin: Status line plugin
struct StatusLinePlugin {
    name: String,
}

impl StatusLinePlugin {
    fn new() -> Self {
        Self {
            name: "StatusLine".to_string(),
        }
    }
}

impl Plugin for StatusLinePlugin {
    fn name(&self) -> &str {
        &self.name
    }

    fn init(&mut self, _event_bus: &mut EventBus) -> Result<(), Box<dyn std::error::Error>> {
        println!("StatusLine plugin initialized");
        Ok(())
    }

    fn handle_event(&mut self, event: &EditorEvent, context: &mut EditorContext) -> Vec<Command> {
        match event {
            EditorEvent::BufferSwitched { from: _, to } => {
                if let Some(buffer) = context.buffer_manager.buffers.iter().find(|b| b.id == *to) {
                    context.status_line = format!(
                        "Buffer {}/{} (ID: {}) | {} | Alt+1-9 to switch | 'CTRL+N' new | 'CTRL+C' quit",
                        context.buffer_manager.current_index + 1,
                        context.buffer_manager.buffer_count(),
                        buffer.id,
                        if buffer.modified { "[Modified]" } else { "[Saved]" }
                    );
                }
            }
            EditorEvent::TextInserted { buffer_id, .. } | EditorEvent::TextDeleted { buffer_id, .. } => {
                if let Some(buffer) = context.buffer_manager.buffers.iter().find(|b| b.id == *buffer_id) {
                    context.status_line = format!(
                        "Buffer {}/{} (ID: {}) | {} | Alt+1-9 to switch | 'CTRL+N' new | 'CTRL+C' quit | Shortcuts: {}",
                        context.buffer_manager.current_index + 1,
                        context.buffer_manager.buffer_count(),
                        buffer.id,
                        if buffer.modified { "[Modified]" } else { "[Saved]" },
                        context.shortcuts.len()
                    );
                }
            }
            _ => {}
        }
        Vec::new()
    }
}

fn create_core_handlers() -> Vec<EventHandler> {
    let mut handlers: Vec<EventHandler> = Vec::new();

    // Key handling
    handlers.push(Box::new(|event: &EditorEvent, _context: &mut EditorContext| -> Vec<Command> {
        if let EditorEvent::KeyPress { key, modifiers } = event {
            match (key, modifiers) {
                // Alt + Number combinations for buffer switching
                (KeyCode::Char('1'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(0)],
                (KeyCode::Char('2'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(1)],
                (KeyCode::Char('3'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(2)],
                (KeyCode::Char('4'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(3)],
                (KeyCode::Char('5'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(4)],
                (KeyCode::Char('6'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(5)],
                (KeyCode::Char('7'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(6)],
                (KeyCode::Char('8'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(7)],
                (KeyCode::Char('9'), m) if m.contains(KeyModifiers::ALT) => vec![Command::SwitchBuffer(8)],

                // Regular keys
                (KeyCode::Char('c'), m) if m.contains(KeyModifiers::CONTROL) => vec![Command::Quit],
                (KeyCode::Char('n'), m) if m.contains(KeyModifiers::CONTROL) => vec![Command::CreateBuffer],
                // Other Stuff
                (KeyCode::Backspace, _) => vec![Command::DeleteChar],
                (KeyCode::Char(c), _) => vec![Command::InsertChar(*c)],
                (KeyCode::Enter, _) => vec![Command::NewLine],
                (KeyCode::Left, _) => vec![Command::MoveCursor { x: -1, y: 0 }],
                (KeyCode::Right, _) => vec![Command::MoveCursor { x: 1, y: 0 }],
                (KeyCode::Up, _) => vec![Command::MoveCursor { x: 0, y: -1 }],
                (KeyCode::Down, _) => vec![Command::MoveCursor { x: 0, y: 1 }],
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        }
    }));

    // Render handler
    handlers.push(Box::new(|event: &EditorEvent, context: &mut EditorContext| -> Vec<Command> {
        if let EditorEvent::Render = event {
            let mut stdout = io::stdout();
            let _ = execute!(stdout, Clear(ClearType::All));

            let buffer = context.buffer_manager.current_buffer_immutable();

            // Use status line from context (potentially modified by plugins)
            let status = if context.status_line.is_empty() {
                format!("Buffer {}/{} (ID: {})",
                    context.buffer_manager.current_index + 1,
                    context.buffer_manager.buffer_count(),
                    buffer.id
                )
            } else {
                context.status_line.clone()
            };

            let _ = execute!(stdout, MoveTo(0, 0), Print(&status));

            // Display buffer content starting from line 2
            for (y, line) in buffer.lines.iter().enumerate() {
                let _ = execute!(stdout, MoveTo(0, (y + 2) as u16), Print(line));
            }

            // Position cursor correctly
            let _ = execute!(stdout, MoveTo(buffer.cursor_x as u16, (buffer.cursor_y + 2) as u16));
            let _ = stdout.flush();
        }
        Vec::new()
    }));

    handlers
}

fn execute_commands(commands: Vec<Command>, context: &mut EditorContext, event_bus: &mut EventBus) {
    for command in commands {
        match command {
            Command::InsertChar(c) => {
                let buffer_id = context.buffer_manager.current_buffer().id;
                let pos = context.buffer_manager.current_buffer().insert(c);
                let _ = event_bus.emit(EditorEvent::TextInserted {
                    buffer_id,
                    pos,
                    text: c.to_string(),
                }, context);
            }
            Command::DeleteChar => {
                let buffer_id = context.buffer_manager.current_buffer().id;
                if let Some((pos, text)) = context.buffer_manager.current_buffer().delete_char() {
                    let _ = event_bus.emit(EditorEvent::TextDeleted { buffer_id, pos, text }, context);
                }
            }
            Command::MoveCursor { x, y } => {
                let buffer_id = context.buffer_manager.current_buffer().id;
                let (old_pos, new_pos) = context.buffer_manager.current_buffer().move_cursor(x, y);
                if old_pos != new_pos {
                    let _ = event_bus.emit(EditorEvent::CursorMoved { buffer_id, old_pos, new_pos }, context);
                }
            }
            Command::CreateBuffer => {
                let old_id = context.buffer_manager.current_buffer_immutable().id;
                let buffer_id = context.buffer_manager.add_buffer();
                let _ = event_bus.emit(EditorEvent::BufferCreated { buffer_id }, context);
                let _ = event_bus.emit(EditorEvent::BufferSwitched {
                    from: old_id,
                    to: buffer_id
                }, context);
            }
            Command::SwitchBuffer(index) => {
                if let Some((from, to)) = context.buffer_manager.switch_buffer(index) {
                    let _ = event_bus.emit(EditorEvent::BufferSwitched { from, to }, context);
                }
            }
            Command::NewLine => {
                let buffer = context.buffer_manager.current_buffer();
                let buffer_id = buffer.id;
                let current_line = &mut buffer.lines[buffer.cursor_y];
                let new_line = current_line.split_off(buffer.cursor_x);
                buffer.lines.insert(buffer.cursor_y + 1, new_line);
                buffer.cursor_y += 1;
                buffer.cursor_x = 0;
                buffer.modified = true;

                let _ = event_bus.emit(EditorEvent::TextInserted {
                    buffer_id,
                    pos: (buffer.cursor_x, buffer.cursor_y),
                    text: "\n".to_string(),
                }, context);
            }
            Command::Quit => {
                let _ = disable_raw_mode();
                std::process::exit(0);
            },
            Command::Custom { name, data } => {
                // Custom commands can be handled by plugins
                println!("Custom command: {} with data: {:?}", name, data);
            }
            _ => {} // Handle other commands as needed
        }
    }
}

fn main() -> io::Result<()> {
    enable_raw_mode()?;

    let buffer_manager = BufferManager::new();
    let mut context = EditorContext::new(buffer_manager);
    let mut bus = EventBus::new();

    // Add core handlers
    let handlers = create_core_handlers();
    for handler in handlers {
        bus.subscribe(handler);
    }

    // Add plugins
    let _ = bus.add_plugin(Box::new(StatusLinePlugin::new()));

    // Initial render
    let commands = bus.emit(EditorEvent::Render, &mut context);
    execute_commands(commands, &mut context, &mut bus);

    // Main loop
    loop {
        if let Event::Key(key_event) = event::read()? {
            if key_event.kind == KeyEventKind::Press {
                let commands = bus.emit(EditorEvent::KeyPress {
                    key: key_event.code,
                    modifiers: key_event.modifiers
                }, &mut context);

                execute_commands(commands, &mut context, &mut bus);

                let render_commands = bus.emit(EditorEvent::Render, &mut context);
                execute_commands(render_commands, &mut context, &mut bus);
            }
        }
    }
}
