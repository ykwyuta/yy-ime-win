#![windows_subsystem = "windows"]

mod input;
mod storage;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW, Registry::*, SystemServices::SS_NOPREFIX,
        Threading::CreateMutexW,
    },
    UI::{
        Controls::*,
        Input::{
            Ime::{HIMC, ImmAssociateContext},
            KeyboardAndMouse::*,
        },
        Shell::*,
        WindowsAndMessaging::*,
    },
};
use windows::core::{PCWSTR, Result, w};
use yy_ime_core::{
    Snippet,
    catalog::{Catalog, Entry},
};
use zeroize::Zeroizing;

const TITLE: PCWSTR = w!("YY IME (Rust)");
const TRAY: u32 = WM_APP + 1;
const INSERT_PENDING: u32 = WM_APP + 2;
const NAV_COMMAND: u16 = 100;
const NAV_WORD: u16 = 101;
const NAV_SNIPPET: u16 = 102;
const NAV_SETTINGS: u16 = 103;
const SHORTCUT: u16 = 104;
const STATUS: u16 = 105;
const QUERY: u16 = 110;
const SHELL: u16 = 111;
const RESULTS: u16 = 112;
const DETAIL: u16 = 113;
const COMPLETE: u16 = 114;
const COPY: u16 = 115;
const INSERT: u16 = 116;
const SOURCE: u16 = 120;
const CATEGORY: u16 = 121;
const SNIPPETS: u16 = 122;
const SNIP_TITLE: u16 = 123;
const SNIP_CATEGORY: u16 = 124;
const BODY: u16 = 125;
const NEW: u16 = 126;
const SAVE: u16 = 127;
const DELETE: u16 = 128;
const PASSWORD: u16 = 129;
const CONFIRM: u16 = 130;
const UNLOCK: u16 = 131;
const LOCK: u16 = 132;
const PASSWORD_LABEL: u16 = 133;
const CLEAR_HISTORY: u16 = 140;
const LICENSE: u16 = 141;

thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn msg(hwnd: HWND, code: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, code, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

fn write(hwnd: HWND, text: &str) {
    let value = wide(text);
    let _ = unsafe { SetWindowTextW(hwnd, PCWSTR(value.as_ptr())) };
}

fn text(hwnd: HWND) -> String {
    let size = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut buffer = vec![0u16; size + 1];
    let count = unsafe { GetWindowTextW(hwnd, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..count])
}

fn show(hwnd: HWND, visible: bool) {
    let _ = unsafe { ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE }) };
}

fn list(hwnd: HWND, items: impl IntoIterator<Item = impl AsRef<str>>, combo: bool) {
    let (reset, append) = if combo {
        (CB_RESETCONTENT, CB_ADDSTRING)
    } else {
        (LB_RESETCONTENT, LB_ADDSTRING)
    };
    msg(hwnd, reset, 0, 0);
    for item in items {
        let value = wide(item.as_ref());
        msg(hwnd, append, 0, value.as_ptr() as isize);
    }
}

fn selection(hwnd: HWND, combo: bool) -> Option<usize> {
    usize::try_from(msg(
        hwnd,
        if combo { CB_GETCURSEL } else { LB_GETCURSEL },
        0,
        0,
    ))
    .ok()
}

fn select(hwnd: HWND, index: usize, combo: bool) {
    msg(
        hwnd,
        if combo { CB_SETCURSEL } else { LB_SETCURSEL },
        index,
        0,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Command,
    Word,
    Snippet,
    Settings,
}

struct App {
    window: HWND,
    controls: HashMap<u16, HWND>,
    font: HFONT,
    page: Page,
    tray: NOTIFYICONDATAW,
    has_tray: bool,
    linux: Catalog,
    powershell: Catalog,
    command_query: String,
    word_query: String,
    results: Vec<Entry>,
    snippets: Vec<Snippet>,
    phrases: [Vec<Snippet>; 2],
    source: usize,
    categories: Vec<String>,
    filtered: Vec<usize>,
    editing: Option<usize>,
    folder: PathBuf,
    vault: Option<storage::Vault>,
    open_until: Option<Instant>,
    retry_after: Option<Instant>,
    failures: usize,
    target: Option<input::Target>,
    reading: Option<(input::Target, Receiver<String>, Instant, bool)>,
    pending: Option<(input::Target, Zeroizing<String>)>,
}

impl App {
    fn new(window: HWND, module: HINSTANCE) -> Result<Self> {
        let folder = storage::data_dir().map_err(|_| windows::core::Error::from_hresult(E_FAIL))?;
        let snippets = storage::load(&folder.join("snippets.json")).map_err(|error| {
            windows::core::Error::new(E_FAIL, format!("定型文を読み込めませんでした。\n{error}"))
        })?;
        let mut controls = HashMap::new();
        let font = unsafe {
            CreateFontW(
                -17,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Yu Gothic UI"),
            )
        };
        let mut create = |id, class, label, style: WINDOW_STYLE, border| -> Result<()> {
            let hwnd = unsafe {
                CreateWindowExW(
                    if border {
                        WS_EX_CLIENTEDGE
                    } else {
                        WINDOW_EX_STYLE(0)
                    },
                    class,
                    label,
                    WS_CHILD | style,
                    0,
                    0,
                    0,
                    0,
                    Some(window),
                    Some(HMENU(id as usize as *mut _)),
                    Some(module),
                    None,
                )?
            };
            msg(hwnd, WM_SETFONT, font.0 as usize, 0);
            controls.insert(id, hwnd);
            Ok(())
        };
        for (id, label) in [
            (NAV_COMMAND, w!("コマンド")),
            (NAV_WORD, w!("英単語")),
            (NAV_SNIPPET, w!("定型文")),
            (NAV_SETTINGS, w!("設定")),
            (COMPLETE, w!("補完")),
            (COPY, w!("コピー")),
            (INSERT, w!("挿入")),
            (NEW, w!("新規")),
            (SAVE, w!("保存")),
            (DELETE, w!("削除")),
            (UNLOCK, w!("解錠")),
            (LOCK, w!("施錠")),
            (CLEAR_HISTORY, w!("変換学習を消去")),
            (LICENSE, w!("ライセンス")),
        ] {
            create(id, w!("BUTTON"), label, WS_TABSTOP, false)?;
        }
        for id in [SHORTCUT, STATUS, PASSWORD_LABEL] {
            create(id, w!("STATIC"), w!(""), WINDOW_STYLE(SS_NOPREFIX.0), false)?;
        }
        for id in [SHELL, SOURCE, CATEGORY] {
            create(
                id,
                w!("COMBOBOX"),
                w!(""),
                WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
                false,
            )?;
        }
        for id in [RESULTS, SNIPPETS] {
            create(
                id,
                w!("LISTBOX"),
                w!(""),
                WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(LBS_NOTIFY as u32),
                true,
            )?;
        }
        for (id, flags) in [
            (QUERY, ES_AUTOHSCROLL),
            (SNIP_TITLE, ES_AUTOHSCROLL),
            (SNIP_CATEGORY, ES_AUTOHSCROLL),
            (PASSWORD, ES_PASSWORD | ES_AUTOHSCROLL),
            (CONFIRM, ES_PASSWORD | ES_AUTOHSCROLL),
            (BODY, ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL),
            (DETAIL, ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY),
        ] {
            let scroll = if flags & ES_MULTILINE != 0 {
                WS_VSCROLL
            } else {
                WINDOW_STYLE(0)
            };
            create(
                id,
                w!("EDIT"),
                w!(""),
                WS_TABSTOP | scroll | WINDOW_STYLE(flags as u32),
                true,
            )?;
        }
        let mut tray = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
            ..Default::default()
        };
        let tooltip = wide("YY IME (Rust)");
        tray.szTip[..tooltip.len()].copy_from_slice(&tooltip);
        let has_tray = unsafe { Shell_NotifyIconW(NIM_ADD, &tray) }.as_bool();
        let mut result = Self {
            window,
            controls,
            font,
            page: Page::Command,
            tray,
            has_tray,
            powershell: Catalog::bundled(false),
            linux: Catalog::bundled(true),
            command_query: String::new(),
            word_query: String::new(),
            results: Vec::new(),
            snippets,
            phrases: [yy_ime_core::phrases(false), yy_ime_core::phrases(true)],
            source: 0,
            categories: Vec::new(),
            filtered: Vec::new(),
            editing: None,
            folder,
            vault: None,
            open_until: None,
            retry_after: None,
            failures: 0,
            target: None,
            reading: None,
            pending: None,
        };
        list(result.h(SHELL), ["PowerShell", "Linux"], true);
        select(result.h(SHELL), 0, true);
        list(
            result.h(SOURCE),
            ["日本語の例文", "英語の例文", "マイ定型文", "暗号化定型文"],
            true,
        );
        select(result.h(SOURCE), 0, true);
        for (id, limit) in [
            (QUERY, 4096),
            (SNIP_TITLE, 100),
            (SNIP_CATEGORY, 60),
            (PASSWORD, 256),
            (CONFIRM, 256),
            (BODY, 12_000),
        ] {
            msg(result.h(id), EM_SETLIMITTEXT, limit, 0);
        }
        for id in [QUERY, PASSWORD, CONFIRM] {
            let _ = unsafe { ImmAssociateContext(result.h(id), HIMC::default()) };
        }
        for (id, hint) in [
            (QUERY, "コマンド行"),
            (SNIP_TITLE, "題名"),
            (SNIP_CATEGORY, "カテゴリ"),
            (PASSWORD, "パスワード"),
            (CONFIRM, "パスワードを再入力"),
        ] {
            let hint = wide(hint);
            msg(result.h(id), EM_SETCUEBANNER, 0, hint.as_ptr() as isize);
        }
        let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let shortcut = unsafe {
            if RegisterHotKey(Some(window), 1, modifiers, u32::from(b'K')).is_ok() {
                "Ctrl+Alt+K"
            } else if RegisterHotKey(Some(window), 1, modifiers, u32::from(b'J')).is_ok() {
                "Ctrl+Alt+J"
            } else {
                "通知領域から開く"
            }
        };
        write(
            result.h(SHORTCUT),
            &format!("{shortcut}   選択テキストを調べる"),
        );
        result.refresh_search();
        result.layout();
        unsafe {
            SetTimer(Some(window), 1, 75, None);
        }
        Ok(result)
    }

    fn h(&self, id: u16) -> HWND {
        self.controls[&id]
    }
    fn status(&self, message: &str) {
        write(self.h(STATUS), message);
    }

    fn layout(&self) {
        let mut r = RECT::default();
        if unsafe { GetClientRect(self.window, &mut r) }.is_err() {
            return;
        }
        let width = r.right.max(620);
        let height = r.bottom.max(395);
        for (&id, &hwnd) in &self.controls {
            show(hwnd, id <= STATUS);
        }
        let place = |id, x, y, w, h| {
            let hwnd = self.h(id);
            let _ = unsafe { MoveWindow(hwnd, x, y, w, h, true) };
            show(hwnd, true);
        };
        for (i, id) in [NAV_COMMAND, NAV_WORD, NAV_SNIPPET, NAV_SETTINGS]
            .into_iter()
            .enumerate()
        {
            place(id, 16 + 88 * i as i32, 14, 82, 31);
        }
        place(SHORTCUT, 374, 21, width - 385, 26);
        place(STATUS, 16, height - 29, width - 32, 25);
        let left = (width - 50) * 2 / 5;
        let right_x = left + 31;
        let right = width - right_x - 16;
        let rows = height - 154;
        match self.page {
            Page::Command | Page::Word => {
                let command = self.page == Page::Command;
                if command {
                    place(SHELL, 16, 59, 116, 250);
                }
                let offset = if command { 143 } else { 16 };
                place(QUERY, offset, 59, width - offset - 16, 27);
                place(RESULTS, 16, 100, left, rows);
                place(DETAIL, right_x, 100, right, rows);
                if command {
                    for (i, id) in [COMPLETE, COPY, INSERT].into_iter().enumerate() {
                        place(id, 16 + 90 * i as i32, height - 65, 84, 29);
                    }
                }
            }
            Page::Snippet => {
                place(SOURCE, 16, 59, left, 250);
                let locked = self.source == 3 && self.vault.is_none();
                if locked {
                    place(PASSWORD_LABEL, right_x, 108, right, 30);
                    place(PASSWORD, right_x, 143, right, 28);
                    if !self.folder.join("vault.dat").exists() {
                        place(CONFIRM, right_x, 179, right, 28);
                    }
                    place(UNLOCK, right_x, 217, 126, 31);
                    return;
                }
                place(CATEGORY, right_x, 59, right, 250);
                place(SNIPPETS, 16, 100, left, rows);
                let body_top = if self.source >= 2 {
                    place(SNIP_TITLE, right_x, 100, right, 27);
                    place(SNIP_CATEGORY, right_x, 132, right, 27);
                    for (i, id) in [NEW, SAVE, DELETE].into_iter().enumerate() {
                        place(id, 16 + 90 * (i + 2) as i32, height - 65, 84, 29);
                    }
                    164
                } else {
                    100
                };
                place(BODY, right_x, body_top, right, rows - (body_top - 100));
                place(INSERT, 16, height - 65, 84, 29);
                if self.source == 3 {
                    place(LOCK, 106, height - 65, 84, 29);
                } else {
                    place(COPY, 106, height - 65, 84, 29);
                }
            }
            Page::Settings => {
                place(CLEAR_HISTORY, 16, 59, 146, 32);
                place(LICENSE, 172, 59, 111, 32);
                place(DETAIL, 16, 106, width - 32, height - 151);
            }
        }
    }

    fn navigate(&mut self, page: Page) {
        if page != Page::Snippet {
            self.lock();
        }
        self.page = page;
        match page {
            Page::Command | Page::Word => {
                let query = if page == Page::Command {
                    &self.command_query
                } else {
                    &self.word_query
                };
                write(self.h(QUERY), query);
                let hint = wide(if page == Page::Command {
                    "コマンド行"
                } else {
                    "英単語・熟語"
                });
                msg(self.h(QUERY), EM_SETCUEBANNER, 0, hint.as_ptr() as isize);
                self.refresh_search();
            }
            Page::Snippet => self.refresh_categories(),
            Page::Settings => write(self.h(DETAIL), ""),
        }
        self.layout();
        let focus = match page {
            Page::Command | Page::Word => QUERY,
            Page::Snippet => SOURCE,
            Page::Settings => CLEAR_HISTORY,
        };
        let _ = unsafe { SetFocus(Some(self.h(focus))) };
    }

    fn catalog(&self) -> &Catalog {
        if selection(self.h(SHELL), true) == Some(1) {
            &self.linux
        } else {
            &self.powershell
        }
    }

    fn refresh_search(&mut self) {
        let query = text(self.h(QUERY));
        self.results = if self.page == Page::Command {
            self.command_query = query;
            self.catalog().explain(&self.command_query)
        } else {
            self.word_query = query;
            yy_ime_core::words(&self.word_query)
        };
        list(
            self.h(RESULTS),
            self.results.iter().map(|e| &e.label),
            false,
        );
        if !self.results.is_empty() {
            let best = self
                .results
                .iter()
                .take_while(|e| !e.is_completion())
                .count()
                .saturating_sub(1);
            select(self.h(RESULTS), best, false);
        }
        self.render_result();
    }

    fn render_result(&self) {
        let entry = selection(self.h(RESULTS), false).and_then(|i| self.results.get(i));
        let body = entry.map_or_else(
            || {
                if self.page == Page::Word {
                    "内蔵辞書に見つかりません。".into()
                } else {
                    "カタログに一致するコマンドがありません。".into()
                }
            },
            |entry| {
                format!(
                    "{}\r\n\r\n{}",
                    entry.label,
                    entry.description.replace('\n', "\r\n")
                )
            },
        );
        write(self.h(DETAIL), &body);
        let _ = unsafe { EnableWindow(self.h(COMPLETE), entry.is_some_and(Entry::is_completion)) };
    }

    fn fill(&mut self, item: Option<usize>) {
        self.editing = item;
        let snippet = item.and_then(|i| self.active().get(i));
        for (id, value) in [
            (SNIP_TITLE, snippet.map_or("", |s| &s.title)),
            (SNIP_CATEGORY, snippet.map_or("", |s| &s.category)),
            (BODY, snippet.map_or("", |s| &s.text)),
        ] {
            if id == BODY {
                write(
                    self.h(id),
                    &value.replace("\r\n", "\n").replace('\n', "\r\n"),
                );
            } else {
                write(self.h(id), value);
            }
            msg(self.h(id), EM_EMPTYUNDOBUFFER, 0, 0);
        }
        let _ = unsafe { EnableWindow(self.h(DELETE), item.is_some()) };
    }

    fn active(&self) -> &[Snippet] {
        match self.source {
            0 | 1 => &self.phrases[self.source],
            2 => &self.snippets,
            _ => self
                .vault
                .as_ref()
                .map_or(&[], |vault| vault.items.as_slice()),
        }
    }

    fn refresh_categories(&mut self) {
        let mut categories: Vec<_> = self.active().iter().map(|s| s.category.clone()).collect();
        categories.sort();
        categories.dedup();
        categories.insert(0, "すべてのカテゴリ".into());
        self.categories = categories;
        list(self.h(CATEGORY), &self.categories, true);
        select(self.h(CATEGORY), 0, true);
        self.refresh_snippets();
    }

    fn refresh_snippets(&mut self) {
        let filter = selection(self.h(CATEGORY), true)
            .filter(|i| *i > 0)
            .and_then(|i| self.categories.get(i));
        self.filtered = self
            .active()
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                filter
                    .is_none_or(|name| name == &item.category)
                    .then_some(i)
            })
            .collect();
        list(
            self.h(SNIPPETS),
            self.filtered.iter().map(|&i| &self.active()[i].title),
            false,
        );
        self.fill(None);
        let exists = self.folder.join("vault.dat").exists();
        write(
            self.h(PASSWORD_LABEL),
            if exists {
                "保管庫のパスワード"
            } else {
                "保管庫を作成するパスワード（8文字以上）"
            },
        );
        write(
            self.h(UNLOCK),
            if exists {
                "解錠"
            } else {
                "作成して解錠"
            },
        );
    }

    fn save(&mut self, delete: bool) {
        if self.source < 2 || (self.source == 3 && self.vault.is_none()) {
            return;
        }
        let mut items = self.active().to_vec();
        if delete {
            let Some(i) = self.editing else {
                return;
            };
            if unsafe {
                MessageBoxW(
                    Some(self.window),
                    w!("選択した定型文を削除しますか？"),
                    TITLE,
                    MB_YESNO | MB_ICONQUESTION,
                )
            } != IDYES
            {
                return;
            }
            items.remove(i);
        } else {
            let title = text(self.h(SNIP_TITLE)).trim().to_owned();
            let body = text(self.h(BODY)).replace("\r\n", "\n");
            if title.is_empty() || body.trim().is_empty() {
                self.status("題名と本文を入力してください。");
                return;
            }
            let category = text(self.h(SNIP_CATEGORY)).trim().to_owned();
            let item = Snippet {
                title,
                text: body,
                category: if category.is_empty() {
                    "未分類".to_owned()
                } else {
                    category
                },
            };
            if let Some(i) = self.editing {
                items[i] = item;
            } else {
                items.push(item);
            }
        }
        let result = if self.source == 3 {
            self.vault.as_mut().unwrap().store(items)
        } else {
            storage::save(&self.folder.join("snippets.json"), &items)
                .map(|()| self.snippets = items)
        };
        if result.is_ok() {
            self.refresh_categories();
            self.status(if delete {
                "定型文を削除しました。"
            } else {
                "定型文を保存しました。"
            });
        } else {
            self.status("定型文を保存できませんでした。");
        }
    }

    fn lock(&mut self) {
        self.open_until = None;
        write(self.h(PASSWORD), "");
        write(self.h(CONFIRM), "");
        if self.vault.take().is_some() && self.source == 3 {
            self.refresh_categories();
            self.layout();
        }
    }

    fn unlock(&mut self) {
        if self.retry_after.is_some_and(|until| Instant::now() < until) {
            self.status("パスワードは30秒後に再試行できます。");
            return;
        }
        let path = self.folder.join("vault.dat");
        let password = Zeroizing::new(text(self.h(PASSWORD)));
        let confirm = Zeroizing::new(text(self.h(CONFIRM)));
        write(self.h(PASSWORD), "");
        write(self.h(CONFIRM), "");
        if password.is_empty()
            || (!path.exists() && (password.chars().count() < 8 || *password != *confirm))
        {
            self.status(if path.exists() {
                "パスワードを入力してください。"
            } else {
                "8文字以上の同じパスワードを2回入力してください。"
            });
            return;
        }
        match storage::Vault::open(&path, password.as_bytes()) {
            Ok(vault) => {
                self.failures = 0;
                self.retry_after = None;
                self.vault = Some(vault);
                self.open_until = Some(Instant::now() + Duration::from_secs(60));
                self.refresh_categories();
                self.layout();
                self.status("保管庫を解錠しました。60秒で施錠します。");
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                self.failures += 1;
                if self.failures >= 5 {
                    self.retry_after = Some(Instant::now() + Duration::from_secs(30));
                    self.failures = 0;
                }
                self.status("パスワードを確認してください。保管庫を解錠できませんでした。");
            }
            Err(_) => self.status("保管庫を開けませんでした。"),
        }
    }

    fn show(&self) {
        let _ = unsafe { ShowWindow(self.window, SW_RESTORE) };
        let _ = unsafe { SetForegroundWindow(self.window) };
    }

    fn hide(&mut self) {
        self.lock();
        self.target = None;
        self.pending = None;
        show(self.window, false);
    }

    fn capture(&mut self) {
        let Some(target) = input::Target::capture(self.window) else {
            self.show();
            return;
        };
        if self.reading.is_some() {
            self.show_selection(target, "");
            return;
        }
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let _ = sender.send(input::selection(target));
        });
        self.reading = Some((
            target,
            receiver,
            Instant::now() + Duration::from_millis(500),
            false,
        ));
    }

    fn show_selection(&mut self, target: input::Target, selected: &str) {
        if !target.same_focus() {
            return;
        }
        self.target = Some(target);
        self.show();
        if selected.trim().is_empty() {
            self.status("検索語を入力してください。元のウィンドウに結果を挿入できます。");
            return;
        }
        let commands = self.catalog().explain(selected);
        let words = yy_ime_core::words(selected);
        let command = commands
            .first()
            .is_some_and(|e| !e.is_completion() || words.is_empty());
        if command {
            self.command_query = selected.to_owned();
            self.navigate(Page::Command);
        } else {
            self.word_query = selected.chars().take(300).collect();
            self.navigate(Page::Word);
        }
        self.status("選択テキストを取り込みました。");
    }

    fn tick(&mut self) {
        if self.open_until.is_some_and(|time| Instant::now() >= time) {
            self.lock();
            self.status("定型文の保管庫を施錠しました。");
        }
        let Some((target, rx, deadline, expired)) = self.reading.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(selected) if !expired => self.show_selection(target, &selected),
            Ok(_) | Err(TryRecvError::Disconnected) => {}
            Err(TryRecvError::Empty) => {
                let timed_out = Instant::now() >= deadline;
                if timed_out && !expired {
                    self.show_selection(target, "");
                }
                self.reading = Some((target, rx, deadline, expired || timed_out));
            }
        }
    }

    fn output(&mut self, insert: bool) {
        let value = text(self.h(if self.page == Page::Snippet {
            BODY
        } else {
            QUERY
        }));
        if value.trim().is_empty() {
            self.status("入力する文字がありません。");
            return;
        }
        if !insert {
            if self.page == Page::Snippet && self.source == 3 {
                return;
            }
            if clipboard_win::set_clipboard_string(&value).is_ok() {
                self.status("クリップボードにコピーしました。");
            } else {
                self.status("クリップボードを使えませんでした。");
            }
            return;
        }
        if self.page == Page::Command && value.chars().any(char::is_control) {
            self.status("挿入するコマンド行から改行や制御文字を除いてください。");
            return;
        }
        if self.pending.is_some() {
            return;
        }
        let Some(target) = self.target else {
            self.status("入力先でショートカットを押してパネルを開いてください。");
            return;
        };
        if target.restore() {
            self.pending = Some((target, Zeroizing::new(value)));
            let _ =
                unsafe { PostMessageW(Some(self.window), INSERT_PENDING, WPARAM(0), LPARAM(0)) };
        } else {
            self.status("挿入先を確認できませんでした。");
        }
    }

    fn finish_insert(&mut self) {
        let Some((target, value)) = self.pending.take() else {
            return;
        };
        if input::insert(target, &value) {
            self.hide();
        } else {
            self.show();
            self.status("挿入先を確認できないか、入力が拒否されました。");
        }
    }

    fn command(&mut self, id: u16, notification: u16) {
        match (id, u32::from(notification)) {
            (NAV_COMMAND, BN_CLICKED) => self.navigate(Page::Command),
            (NAV_WORD, BN_CLICKED) => self.navigate(Page::Word),
            (NAV_SNIPPET, BN_CLICKED) => self.navigate(Page::Snippet),
            (NAV_SETTINGS, BN_CLICKED) => self.navigate(Page::Settings),
            (QUERY, EN_CHANGE) | (SHELL, CBN_SELCHANGE) => self.refresh_search(),
            (RESULTS, LBN_SELCHANGE) => self.render_result(),
            (COMPLETE, BN_CLICKED) | (RESULTS, LBN_DBLCLK) if self.page == Page::Command => {
                if let Some(completed) = selection(self.h(RESULTS), false)
                    .and_then(|i| self.results.get(i))
                    .and_then(|e| e.complete(&self.command_query))
                {
                    write(self.h(QUERY), &completed);
                    self.refresh_search();
                    let _ = unsafe { SetFocus(Some(self.h(QUERY))) };
                    let end = completed.encode_utf16().count();
                    msg(self.h(QUERY), EM_SETSEL, end, end as isize);
                }
            }
            (SOURCE, CBN_SELCHANGE) => {
                self.lock();
                self.source = selection(self.h(SOURCE), true).unwrap_or(0);
                self.refresh_categories();
                self.layout();
            }
            (CATEGORY, CBN_SELCHANGE) => self.refresh_snippets(),
            (SNIPPETS, LBN_SELCHANGE) => {
                let index =
                    selection(self.h(SNIPPETS), false).and_then(|i| self.filtered.get(i).copied());
                self.fill(index);
            }
            (NEW, BN_CLICKED) => {
                select(self.h(SNIPPETS), usize::MAX, false);
                self.fill(None);
                let _ = unsafe { SetFocus(Some(self.h(SNIP_TITLE))) };
            }
            (SAVE, BN_CLICKED) => self.save(false),
            (DELETE, BN_CLICKED) => self.save(true),
            (COPY, BN_CLICKED) => self.output(false),
            (INSERT, BN_CLICKED) => self.output(true),
            (LOCK, BN_CLICKED) => {
                self.lock();
                self.status("保管庫を施錠しました。");
            }
            (UNLOCK, BN_CLICKED) => self.unlock(),
            (LICENSE, BN_CLICKED) => {
                write(self.h(DETAIL), &yy_ime_core::LICENSES.replace('\n', "\r\n"))
            }
            (CLEAR_HISTORY, BN_CLICKED) => {
                if unsafe {
                    MessageBoxW(
                        Some(self.window),
                        w!("かな漢字変換の学習履歴を消去しますか？"),
                        TITLE,
                        MB_YESNO | MB_ICONQUESTION,
                    )
                } == IDYES
                {
                    let error = unsafe {
                        RegDeleteTreeW(
                            HKEY_CURRENT_USER,
                            w!("Software\\YY IME Rust\\ConversionHistory"),
                        )
                    };
                    self.status(if error == ERROR_SUCCESS || error == ERROR_FILE_NOT_FOUND {
                        "変換学習を消去しました。"
                    } else {
                        "変換学習を消去できませんでした。"
                    });
                }
            }
            _ => {}
        }
    }

    fn key_down(&mut self, control: HWND, key: VIRTUAL_KEY) -> bool {
        match key {
            VK_DOWN if control == self.h(QUERY) && !self.results.is_empty() => {
                let _ = unsafe { SetFocus(Some(self.h(RESULTS))) };
            }
            VK_RETURN
                if self.page == Page::Command
                    && (control == self.h(QUERY) || control == self.h(RESULTS))
                    && unsafe { IsWindowEnabled(self.h(COMPLETE)) }.as_bool() =>
            {
                self.command(COMPLETE, BN_CLICKED as u16);
            }
            VK_RETURN
                if self.page == Page::Snippet
                    && self.source == 3
                    && self.vault.is_none()
                    && (control == self.h(PASSWORD) || control == self.h(CONFIRM)) =>
            {
                self.unlock();
            }
            _ => return false,
        }
        true
    }

    fn tray_menu(&self) -> bool {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return false;
            };
            let _ = AppendMenuW(menu, MF_STRING, 1, w!("開く"));
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("終了"));
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let _ = SetForegroundWindow(self.window);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                None,
                self.window,
                None,
            )
            .0;
            let _ = DestroyMenu(menu);
            if chosen == 1 {
                self.show();
            }
            chosen == 2
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.window), 1);
            let _ = KillTimer(Some(self.window), 1);
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.tray);
            let _ = DeleteObject(HGDIOBJ(self.font.0));
        }
    }
}

extern "system" fn window_proc(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if message == WM_DESTROY {
        APP.with(|app| {
            if let Ok(mut app) = app.try_borrow_mut() {
                app.take();
            }
        });
        unsafe {
            PostQuitMessage(0);
        }
        return LRESULT(0);
    }
    // Win32 can re-enter the window procedure when an edit or list box changes.
    let mut close = false;
    let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        APP.with(|cell| {
            let Ok(mut slot) = cell.try_borrow_mut() else {
                return false;
            };
            let Some(app) = slot.as_mut() else {
                return false;
            };
            match message {
                WM_CLOSE if app.has_tray => app.hide(),
                WM_SIZE if wp.0 != SIZE_MINIMIZED as usize => app.layout(),
                WM_SIZE => app.lock(),
                WM_COMMAND => app.command(wp.0 as u16, (wp.0 >> 16) as u16),
                WM_TIMER => app.tick(),
                WM_HOTKEY => app.capture(),
                INSERT_PENDING => app.finish_insert(),
                TRAY if lp.0 == WM_RBUTTONUP as isize => close = app.tray_menu(),
                TRAY if lp.0 == WM_LBUTTONUP as isize => app.show(),
                _ => return false,
            }
            true
        })
    }))
    .unwrap_or(false);
    if close {
        let _ = unsafe { DestroyWindow(window) };
    }
    if handled {
        LRESULT(0)
    } else {
        unsafe { DefWindowProcW(window, message, wp, lp) }
    }
}

fn run() -> Result<()> {
    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\YYImeRust.Panel.52555431"))?;
        let _handle = Owned(mutex);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            MessageBoxW(None, w!("YY IME (Rust) は起動済みです。"), TITLE, MB_OK);
            return Ok(());
        }
        let module = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("YYImeRustPanel");
        let cls = WNDCLASSW {
            hInstance: module,
            lpszClassName: class,
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(None, IDI_APPLICATION)?,
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            ..Default::default()
        };
        if RegisterClassW(&cls) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let window = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class,
            TITLE,
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            780,
            560,
            None,
            None,
            Some(module),
            None,
        )?;
        let app = App::new(window, module)?;
        APP.with(|slot| {
            *slot.borrow_mut() = Some(app);
        });
        show(window, true);
        APP.with(|slot| {
            if let Some(app) = slot.borrow().as_ref() {
                let _ = SetFocus(Some(app.h(QUERY)));
            }
        });

        let mut event = MSG::default();
        loop {
            let next = GetMessageW(&mut event, None, 0, 0).0;
            if next == -1 {
                return Err(windows::core::Error::from_thread());
            }
            if next == 0 {
                break;
            }
            if event.message == WM_KEYDOWN
                && event.wParam.0 == usize::from(VK_ESCAPE.0)
                && (event.hwnd == window || IsChild(window, event.hwnd).as_bool())
            {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
                continue;
            }
            if event.message == WM_KEYDOWN
                && APP.with(|slot| {
                    slot.try_borrow_mut()
                        .ok()
                        .and_then(|mut app| {
                            app.as_mut().map(|app| {
                                app.key_down(event.hwnd, VIRTUAL_KEY(event.wParam.0 as u16))
                            })
                        })
                        .unwrap_or(false)
                })
            {
                continue;
            }
            if !IsDialogMessageW(window, &event).as_bool() {
                let _ = TranslateMessage(&event);
                DispatchMessageW(&event);
            }
        }
    }
    Ok(())
}

struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn main() {
    if let Err(error) = run() {
        let message = wide(&format!("YY IME (Rust) を開けませんでした。\r\n{error}"));
        unsafe {
            MessageBoxW(None, PCWSTR(message.as_ptr()), TITLE, MB_OK | MB_ICONERROR);
        }
    }
}
