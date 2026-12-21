use super::{HISTORY, Lifetime, dictionary_path, guard, wide};
use memmap2::{Mmap, MmapOptions};
use std::cell::{Cell, RefCell};
use std::fs::OpenOptions;
use std::mem::ManuallyDrop;
use std::os::windows::fs::OpenOptionsExt;
use std::rc::Rc;
use std::sync::OnceLock;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::CoTaskMemFree, Registry::*, SystemServices::SS_NOPREFIX, Variant::*},
    UI::{Input::KeyboardAndMouse::*, TextServices::*, WindowsAndMessaging::*},
};
use windows::core::{
    BOOL, Error, GUID, IUnknownImpl, Interface, PCWSTR, Ref, Result, implement, w,
};
use yy_ime_core::kana::{self, Candidate, Dictionary};

static DICTIONARY: OnceLock<Option<Dictionary<Mmap>>> = OnceLock::new();
const FILE_SHARE_READ: u32 = 1;

fn dictionary() -> Option<&'static Dictionary<Mmap>> {
    DICTIONARY
        .get_or_init(|| {
            // Deny writes and deletion while the read-only mapping is live.
            let file = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(dictionary_path().ok()?)
                .ok()?;
            let map = unsafe { MmapOptions::new().map(&file) }.ok()?;
            Dictionary::new(map).ok()
        })
        .as_ref()
}

fn history_slot(reading: &str) -> Vec<u16> {
    let n = reading
        .encode_utf16()
        .fold(0u32, |n, c| n.wrapping_mul(31).wrapping_add(c.into()));
    wide(&(n % 2048).to_string())
}

fn learned(reading: &str) -> Option<String> {
    let name = history_slot(reading);
    let mut buffer = [0u16; 512];
    let mut bytes = (buffer.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            HISTORY,
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    let data = String::from_utf16_lossy(
        &buffer[..(bytes as usize / 2).saturating_sub(1).min(buffer.len())],
    );
    let (key, text) = data.split_once('\t')?;
    (key == reading).then(|| text.to_owned())
}

fn learn(candidate: &Candidate) {
    if candidate.reading.is_empty() || candidate.reading.chars().count() > 40 {
        return;
    }
    let name = history_slot(&candidate.reading);
    let value = wide(&format!("{}\t{}", candidate.reading, candidate.text));
    if value.len() > 512 {
        return;
    }
    let _ = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            HISTORY,
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
    };
}

fn is_sensitive(context: &ITfContext, cookie: u32) -> bool {
    unsafe {
        let value = context
            .GetAppProperty(&GUID_PROP_INPUTSCOPE)
            .and_then(|property| property.GetValue(cookie, &context.GetStart(cookie)?));
        let Ok(mut value) = value else {
            return false;
        };
        let data = &*value.Anonymous.Anonymous;
        let scope = if data.vt == VT_UNKNOWN {
            let unknown = &*data.Anonymous.punkVal;
            unknown
                .as_ref()
                .and_then(|object| object.cast::<ITfInputScope>().ok())
        } else {
            None
        };
        let _ = VariantClear(&mut value);
        let Some(scope) = scope else {
            return false;
        };
        let mut values = std::ptr::null_mut();
        let mut count = 0;
        if scope.GetInputScopes(&mut values, &mut count).is_err() || values.is_null() {
            return false;
        }
        let sensitive = std::slice::from_raw_parts(values, count as usize)
            .iter()
            .any(|item| {
                matches!(
                    *item,
                    IS_PASSWORD | IS_NUMERIC_PASSWORD | IS_NUMERIC_PIN | IS_PRIVATE
                )
            });
        CoTaskMemFree(Some(values.cast()));
        sensitive
    }
}

fn compartment(context: &ITfContext, guid: &GUID) -> bool {
    unsafe {
        let value = context
            .cast::<ITfCompartmentMgr>()
            .and_then(|m| m.GetCompartment(guid))
            .and_then(|c| c.GetValue());
        let Ok(mut value) = value else {
            return false;
        };
        let data = &*value.Anonymous.Anonymous;
        let set = data.vt == VT_I4 && data.Anonymous.lVal != 0;
        let _ = VariantClear(&mut value);
        set
    }
}

#[implement(ITfEditSession)]
struct Edit {
    _lifetime: Lifetime,
    apply: Box<dyn Fn(u32) -> Result<()>>,
}

impl ITfEditSession_Impl for Edit_Impl {
    fn DoEditSession(&self, cookie: u32) -> Result<()> {
        guard(|| (self.apply)(cookie))
    }
}

#[derive(Default)]
struct Session {
    context: Option<ITfContext>,
    composition: Option<ITfComposition>,
    raw: String,
    committed: String,
    choices: Vec<Candidate>,
    index: usize,
    predict: bool,
    learn: bool,
    popup: HWND,
}

impl Session {
    fn close_popup(&mut self) {
        if !self.popup.is_invalid() {
            let _ = unsafe { DestroyWindow(self.popup) };
            self.popup = HWND::default();
        }
    }

    fn start(
        &mut self,
        context: &ITfContext,
        cookie: u32,
        sink: &ITfCompositionSink,
    ) -> Result<()> {
        let range = unsafe {
            context
                .cast::<ITfInsertAtSelection>()?
                .InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, &[])?
        };
        let composition = unsafe {
            context
                .cast::<ITfContextComposition>()?
                .StartComposition(cookie, &range, sink)?
        };
        self.context = Some(context.clone());
        self.composition = Some(composition);
        Ok(())
    }

    fn display(&mut self, cookie: u32, text: &str) -> Result<RECT> {
        let composition = self
            .composition
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let context = self
            .context
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let range = unsafe { composition.GetRange()? };
        let utf16: Vec<_> = text.encode_utf16().collect();
        let mut location = RECT::default();
        unsafe {
            range.SetText(cookie, 0, &utf16)?;
            if let Ok(view) = context.GetActiveView() {
                let mut clipped = BOOL(0);
                let _ = view.GetTextExt(cookie, &range, &mut location, &mut clipped);
            }
            let _ = range.Collapse(cookie, TF_ANCHOR_END);
            let mut selection = TF_SELECTION {
                range: ManuallyDrop::new(Some(range)),
                style: TF_SELECTIONSTYLE {
                    ase: TF_AE_NONE,
                    fInterimChar: BOOL(0),
                },
            };
            let _ = context.SetSelection(cookie, std::slice::from_ref(&selection));
            ManuallyDrop::drop(&mut selection.range);
        }
        Ok(location)
    }

    fn text(&self, flush: bool) -> String {
        let raw = kana::romanize(&self.raw, flush || !self.choices.is_empty());
        let mut text = self.committed.clone();
        if let Some(candidate) = self.choices.get(self.index) {
            text.push_str(&candidate.text);
            text.extend(raw.chars().skip(candidate.consumed));
        } else {
            text.push_str(&raw);
        }
        text
    }

    fn reset(&mut self) {
        self.close_popup();
        *self = Self::default();
    }

    fn finish(&mut self, cookie: u32, commit: bool) -> Result<()> {
        let text = if commit {
            self.text(true)
        } else {
            self.committed.clone()
        };
        self.display(cookie, &text)?;
        if commit
            && self.learn
            && let Some(candidate) = self.choices.get(self.index)
        {
            learn(candidate);
        }
        let composition = self
            .composition
            .as_ref()
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        unsafe {
            composition.EndComposition(cookie)?;
        }
        self.reset();
        Ok(())
    }

    fn show_popup(&mut self, mut location: RECT) {
        unsafe {
            if location == RECT::default() {
                let mut point = POINT::default();
                if GetCursorPos(&mut point).is_err() {
                    return;
                }
                location = RECT {
                    left: point.x,
                    right: point.x + 1,
                    top: point.y,
                    bottom: point.y + 1,
                };
            }
            if self.popup.is_invalid() {
                let Ok(popup) = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP | WS_BORDER | WINDOW_STYLE(SS_NOPREFIX.0),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                ) else {
                    return;
                };
                self.popup = popup;
                let font = GetStockObject(DEFAULT_GUI_FONT);
                SendMessageW(
                    popup,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(0)),
                );
            }
            let mut label = String::new();
            let first = self.index / 8 * 8;
            for (index, candidate) in self.choices.iter().enumerate().skip(first).take(8) {
                label.push_str(if index == self.index {
                    " ▶ "
                } else {
                    "     "
                });
                label.extend(candidate.text.chars().take(42));
                label.push_str("\r\n");
            }
            label.push_str(&format!("  {} / {}", self.index + 1, self.choices.len()));
            let mut utf16 = wide(&label);
            let _ = SetWindowTextW(self.popup, PCWSTR(utf16.as_ptr()));
            let dc = GetDC(Some(self.popup));
            let mut measured = RECT {
                right: 100,
                ..RECT::default()
            };
            if !dc.is_invalid() {
                let old = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
                DrawTextW(dc, &mut utf16, &mut measured, DT_CALCRECT | DT_NOPREFIX);
                SelectObject(dc, old);
                ReleaseDC(Some(self.popup), dc);
            }
            let (width, height) = (
                (measured.right + 22).max(120),
                (measured.bottom + 8).max(32),
            );
            let mut x = location.left;
            let mut y = location.bottom + 2;
            let monitor = MonitorFromRect(&location, MONITOR_DEFAULTTONEAREST);
            let mut monitor_info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut monitor_info).as_bool() {
                let work = monitor_info.rcWork;
                x = x.min(work.right - width).max(work.left);
                if y + height > work.bottom {
                    y = (location.top - height - 2).max(work.top);
                }
            }
            let _ = SetWindowPos(
                self.popup,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close_popup();
    }
}

#[implement(
    ITfTextInputProcessorEx,
    ITfKeyEventSink,
    ITfCompositionSink,
    ITfThreadMgrEventSink
)]
pub struct Service {
    _lifetime: Lifetime,
    id: Cell<u32>,
    keys: RefCell<Option<ITfKeystrokeMgr>>,
    source: RefCell<Option<(ITfSource, u32)>>,
    state: RefCell<Session>,
    japanese: Cell<bool>,
    allow_popup: Cell<bool>,
}

impl Service {
    pub fn new() -> Self {
        Self {
            _lifetime: Lifetime::new(),
            id: Cell::new(0),
            keys: RefCell::new(None),
            source: RefCell::new(None),
            state: RefCell::new(Session::default()),
            japanese: Cell::new(true),
            allow_popup: Cell::new(true),
        }
    }
}

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

fn character(key: VIRTUAL_KEY, data: LPARAM) -> Option<char> {
    let mut keyboard = [0; 256];
    let mut text = [0; 8];
    unsafe {
        GetKeyboardState(&mut keyboard).ok()?;
    }
    let scan = ((data.0 as u32) >> 16) & 0xff;
    let count = unsafe {
        ToUnicodeEx(
            key.0.into(),
            scan,
            &keyboard,
            &mut text,
            4,
            Some(GetKeyboardLayout(0)),
        )
    };
    if count == 1 {
        char::from_u32(text[0].into())
    } else {
        None
    }
}

impl Service_Impl {
    fn request(
        &self,
        context: &ITfContext,
        flags: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
        apply: impl Fn(u32) -> Result<()> + 'static,
    ) -> Result<()> {
        let session: ITfEditSession = Edit {
            _lifetime: Lifetime::new(),
            apply: Box::new(apply),
        }
        .into();
        unsafe {
            context
                .RequestEditSession(self.id.get(), &session, flags | TF_ES_READWRITE)?
                .ok()
        }
    }

    fn focus_changed(&self) {
        let old = self.state.try_borrow_mut().ok().and_then(|mut state| {
            let old = state.context.take().zip(state.composition.take());
            state.reset();
            old
        });
        if let Some((context, composition)) = old {
            let _ = self.request(&context, TF_ES_ASYNCDONTCARE, move |cookie| unsafe {
                composition.EndComposition(cookie)
            });
        }
    }

    fn wants(&self, context: &ITfContext, key: VIRTUAL_KEY, data: LPARAM) -> bool {
        if down(VK_MENU)
            || down(VK_LWIN)
            || down(VK_RWIN)
            || compartment(context, &GUID_COMPARTMENT_KEYBOARD_DISABLED)
            || compartment(context, &GUID_COMPARTMENT_EMPTYCONTEXT)
        {
            return false;
        }
        if key == VK_KANJI || (key == VK_SPACE && down(VK_CONTROL)) {
            return true;
        }
        if !self.japanese.get() || down(VK_CONTROL) {
            return false;
        }
        let Ok(state) = self.state.try_borrow() else {
            return false;
        };
        let composing = state.context.as_ref() == Some(context);
        if composing
            && matches!(
                key,
                VK_SPACE
                    | VK_TAB
                    | VK_RETURN
                    | VK_ESCAPE
                    | VK_BACK
                    | VK_F6
                    | VK_F7
                    | VK_UP
                    | VK_DOWN
                    | VK_LEFT
                    | VK_RIGHT
                    | VK_HOME
                    | VK_END
                    | VK_DELETE
            )
        {
            return true;
        }
        character(key, data).is_some_and(|c| {
            c.is_ascii_alphabetic() || (composing && c.is_ascii_digit()) || "-,.[]/~!?'".contains(c)
        })
    }
}

impl Service {
    fn edit_key(
        &self,
        context: &ITfContext,
        cookie: u32,
        key: VIRTUAL_KEY,
        data: LPARAM,
        sink: &ITfCompositionSink,
    ) -> Result<bool> {
        if is_sensitive(context, cookie) {
            return Ok(false);
        }
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return Ok(false);
        };
        if key == VK_KANJI || (key == VK_SPACE && down(VK_CONTROL)) {
            if state.composition.is_some() {
                state.finish(cookie, true)?;
            }
            self.japanese.set(!self.japanese.get());
            return Ok(true);
        }
        if state.composition.is_none() {
            let Some(c) = character(key, data) else {
                return Ok(false);
            };
            state.start(context, cookie, sink)?;
            state.raw.push(c);
        } else {
            match key {
                VK_ESCAPE if state.choices.is_empty() => {
                    state.finish(cookie, false)?;
                    return Ok(true);
                }
                VK_ESCAPE => state.choices.clear(),
                VK_RETURN => {
                    let reading = kana::romanize(&state.raw, true);
                    if let Some(choice) = state
                        .choices
                        .get(state.index)
                        .cloned()
                        .filter(|c| c.consumed < reading.chars().count())
                    {
                        if state.learn {
                            learn(&choice);
                        }
                        state.committed.push_str(&choice.text);
                        state.raw = reading.chars().skip(choice.consumed).collect();
                        state.choices.clear();
                    } else {
                        state.finish(cookie, true)?;
                        return Ok(true);
                    }
                }
                VK_BACK => {
                    if state.choices.is_empty() {
                        state.raw.pop();
                    }
                    if state.raw.is_empty() {
                        state.finish(cookie, false)?;
                        return Ok(true);
                    }
                    state.choices.clear();
                }
                VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_DELETE => {
                    state.finish(cookie, true)?;
                    return Ok(false);
                }
                VK_UP | VK_DOWN if state.choices.is_empty() => {
                    state.finish(cookie, true)?;
                    return Ok(false);
                }
                VK_F6 | VK_F7 => {
                    let raw = kana::romanize(&state.raw, true);
                    let text = if key == VK_F7 {
                        kana::katakana(&raw)
                    } else {
                        raw.clone()
                    };
                    state.choices = vec![Candidate {
                        text,
                        reading: String::new(),
                        consumed: raw.chars().count(),
                    }];
                    state.index = 0;
                    state.predict = false;
                    state.learn = false;
                }
                VK_SPACE | VK_TAB | VK_UP | VK_DOWN => {
                    let predict = key == VK_TAB;
                    if state.choices.is_empty() || (predict && !state.predict) {
                        let reading = kana::romanize(&state.raw, true);
                        let learned = learned(&reading);
                        state.choices = dictionary().map_or_else(
                            || {
                                [reading.clone(), kana::katakana(&reading)]
                                    .into_iter()
                                    .map(|text| Candidate {
                                        text,
                                        reading: reading.clone(),
                                        consumed: reading.chars().count(),
                                    })
                                    .collect()
                            },
                            |d| d.convert(&reading, predict, learned.as_deref()),
                        );
                        state.index = 0;
                        state.predict = predict;
                        state.learn = true;
                    } else {
                        let count = state.choices.len();
                        let delta = if key == VK_UP || down(VK_SHIFT) {
                            count - 1
                        } else {
                            1
                        };
                        state.index = (state.index + delta) % count;
                    }
                }
                _ => {
                    let Some(c) = character(key, data) else {
                        return Ok(false);
                    };
                    if !state.choices.is_empty() || state.raw.len() >= 256 {
                        state.finish(cookie, true)?;
                        state.start(context, cookie, sink)?;
                    }
                    state.raw.push(c);
                }
            }
        }
        let text = state.text(false);
        let location = state.display(cookie, &text)?;
        if !state.choices.is_empty() && self.allow_popup.get() {
            state.show_popup(location);
        } else {
            state.close_popup();
        }
        Ok(true)
    }
}

impl ITfTextInputProcessor_Impl for Service_Impl {
    fn Activate(&self, manager: Ref<ITfThreadMgr>, id: u32) -> Result<()> {
        self.ActivateEx(manager, id, 0)
    }

    fn Deactivate(&self) -> Result<()> {
        guard(|| {
            self.focus_changed();
            if let Some((source, cookie)) = self.source.borrow_mut().take() {
                let _ = unsafe { source.UnadviseSink(cookie) };
            }
            if let Some(manager) = self.keys.borrow_mut().take() {
                let _ = unsafe { manager.UnadviseKeyEventSink(self.id.get()) };
            }
            self.id.set(0);
            Ok(())
        })
    }
}

impl ITfTextInputProcessorEx_Impl for Service_Impl {
    fn ActivateEx(&self, manager: Ref<ITfThreadMgr>, id: u32, flags: u32) -> Result<()> {
        guard(|| {
            if flags & TF_TMAE_SECUREMODE != 0 {
                return Err(Error::from_hresult(E_ACCESSDENIED));
            }
            let manager = manager.ok()?;
            let keys: ITfKeystrokeMgr = manager.cast()?;
            let sink: ITfKeyEventSink = self.to_interface();
            unsafe {
                keys.AdviseKeyEventSink(id, &sink, true)?;
            }
            self.id.set(id);
            *self.keys.borrow_mut() = Some(keys);
            self.allow_popup
                .set(flags & TF_TMAE_UIELEMENTENABLEDONLY == 0);
            if let Ok(source) = manager.cast::<ITfSource>() {
                let sink: ITfThreadMgrEventSink = self.to_interface();
                if let Ok(cookie) = unsafe { source.AdviseSink(&ITfThreadMgrEventSink::IID, &sink) }
                {
                    *self.source.borrow_mut() = Some((source, cookie));
                }
            }
            Ok(())
        })
    }
}

impl ITfKeyEventSink_Impl for Service_Impl {
    fn OnSetFocus(&self, foreground: BOOL) -> Result<()> {
        guard(|| {
            if !foreground.as_bool() {
                self.focus_changed();
            }
            Ok(())
        })
    }
    fn OnTestKeyDown(&self, ctx: Ref<ITfContext>, key: WPARAM, data: LPARAM) -> Result<BOOL> {
        guard(|| {
            Ok(ctx
                .as_ref()
                .is_some_and(|c| self.wants(c, VIRTUAL_KEY(key.0 as u16), data))
                .into())
        })
    }
    fn OnKeyDown(&self, ctx: Ref<ITfContext>, key: WPARAM, data: LPARAM) -> Result<BOOL> {
        guard(|| {
            let context = ctx.ok()?;
            let key = VIRTUAL_KEY(key.0 as u16);
            let old_context = self.state.try_borrow().ok().and_then(|s| s.context.clone());
            if old_context.as_ref().is_some_and(|old| old != context) {
                self.focus_changed();
            }
            if !self.wants(context, key, data) {
                return Ok(false.into());
            }
            let service = self.to_object();
            let sink: ITfCompositionSink = self.to_interface();
            let edited = context.clone();
            let consumed = Rc::new(Cell::new(false));
            let outcome = Rc::clone(&consumed);
            let result = self.request(context, TF_ES_SYNC, move |cookie| {
                outcome.set(service.edit_key(&edited, cookie, key, data, &sink)?);
                Ok(())
            });
            Ok((result.is_ok() && consumed.get()).into())
        })
    }
    fn OnTestKeyUp(&self, _: Ref<ITfContext>, _: WPARAM, _: LPARAM) -> Result<BOOL> {
        Ok(false.into())
    }
    fn OnKeyUp(&self, _: Ref<ITfContext>, _: WPARAM, _: LPARAM) -> Result<BOOL> {
        Ok(false.into())
    }
    fn OnPreservedKey(&self, _: Ref<ITfContext>, _: *const GUID) -> Result<BOOL> {
        Ok(false.into())
    }
}

impl ITfCompositionSink_Impl for Service_Impl {
    fn OnCompositionTerminated(&self, _: u32, composition: Ref<ITfComposition>) -> Result<()> {
        guard(|| {
            if let Ok(mut state) = self.state.try_borrow_mut()
                && state.composition.as_ref() == composition.as_ref()
            {
                state.reset();
            }
            Ok(())
        })
    }
}

impl ITfThreadMgrEventSink_Impl for Service_Impl {
    fn OnInitDocumentMgr(&self, _: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnUninitDocumentMgr(&self, _: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnSetFocus(&self, _: Ref<ITfDocumentMgr>, _: Ref<ITfDocumentMgr>) -> Result<()> {
        guard(|| {
            self.focus_changed();
            Ok(())
        })
    }
    fn OnPushContext(&self, _: Ref<ITfContext>) -> Result<()> {
        Ok(())
    }
    fn OnPopContext(&self, context: Ref<ITfContext>) -> Result<()> {
        guard(|| {
            let current = self.state.try_borrow().ok().and_then(|s| s.context.clone());
            if current.as_ref() == context.as_ref() {
                self.focus_changed();
            }
            Ok(())
        })
    }
}
