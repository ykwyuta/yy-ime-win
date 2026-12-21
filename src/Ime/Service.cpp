#include "Kana.h"

#include <msctf.h>
#include <initguid.h>
#include <inputscope.h>
#include <wrl/client.h>
#include <atomic>
#include <algorithm>
#include <functional>
#include <new>

using Microsoft::WRL::ComPtr;

namespace {
constexpr GUID serviceId{0xfef464e5, 0xe45c, 0x465d, {0x96, 0x49, 0xf2, 0x1c, 0xe7, 0x64, 0xb0, 0xe6}};
constexpr GUID profileId{0x8b4e98a9, 0xe2a8, 0x4ec6, {0x93, 0x0f, 0x86, 0x11, 0xbf, 0xd2, 0x93, 0xa8}};
constexpr LANGID japanese = 0x0411;
constexpr wchar_t title[] = L"YY IME";
HINSTANCE instance;
std::atomic<long> objects{};

struct Lifetime {
    Lifetime() { ++objects; }
    ~Lifetime() { --objects; }
    ULONG AddReference() { return ++refs; }
    template<class T> ULONG ReleaseReference(T* item) {
        const auto remaining = --refs;
        if (!remaining) delete item;
        return remaining;
    }
    std::atomic<ULONG> refs{1};
};

class EditSession final : public ITfEditSession, private Lifetime {
public:
    explicit EditSession(std::function<HRESULT(TfEditCookie)> action) : action_(std::move(action)) {}
    STDMETHODIMP QueryInterface(REFIID iid, void** object) override {
        *object = nullptr;
        if (iid != IID_IUnknown && iid != __uuidof(ITfEditSession)) return E_NOINTERFACE;
        *object = static_cast<ITfEditSession*>(this);
        AddRef();
        return S_OK;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return AddReference(); }
    STDMETHODIMP_(ULONG) Release() override { return ReleaseReference(this); }
    STDMETHODIMP DoEditSession(TfEditCookie cookie) override {
        try { return action_(cookie); }
        catch (...) { return E_FAIL; }
    }
private:
    std::function<HRESULT(TfEditCookie)> action_;
};

bool CompartmentSet(IUnknown* source, REFGUID key) {
    ComPtr<ITfCompartmentMgr> manager;
    ComPtr<ITfCompartment> compartment;
    VARIANT value{};
    const bool set = SUCCEEDED(source->QueryInterface(IID_PPV_ARGS(&manager))) &&
        SUCCEEDED(manager->GetCompartment(key, &compartment)) &&
        SUCCEEDED(compartment->GetValue(&value)) && value.vt == VT_I4 && value.lVal != 0;
    VariantClear(&value);
    return set;
}

bool Sensitive(ITfContext* context, TfEditCookie cookie) {
    ComPtr<ITfReadOnlyProperty> property;
    ComPtr<ITfRange> range;
    if (FAILED(context->GetAppProperty(GUID_PROP_INPUTSCOPE, &property)) ||
        FAILED(context->GetStart(cookie, &range))) return false;
    VARIANT value{};
    ComPtr<ITfInputScope> scope;
    if (SUCCEEDED(property->GetValue(cookie, range.Get(), &value)) &&
        value.vt == VT_UNKNOWN && value.punkVal) value.punkVal->QueryInterface(IID_PPV_ARGS(&scope));
    VariantClear(&value);
    if (!scope) return false;
    InputScope* scopes = nullptr;
    UINT count = 0;
    if (FAILED(scope->GetInputScopes(&scopes, &count))) return false;
    bool sensitive = false;
    for (UINT i = 0; i < count; ++i)
        sensitive |= scopes[i] == IS_PASSWORD || scopes[i] == IS_NUMERIC_PASSWORD ||
            scopes[i] == IS_NUMERIC_PIN || scopes[i] == IS_PRIVATE;
    CoTaskMemFree(scopes);
    return sensitive;
}

class Service final : public ITfTextInputProcessorEx, public ITfKeyEventSink,
    public ITfCompositionSink, public ITfThreadMgrEventSink, private Lifetime {
public:
    ~Service() { HidePopup(); }

    STDMETHODIMP QueryInterface(REFIID iid, void** object) override {
        *object = nullptr;
        if (iid == IID_IUnknown || iid == __uuidof(ITfTextInputProcessor) || iid == __uuidof(ITfTextInputProcessorEx))
            *object = static_cast<ITfTextInputProcessorEx*>(this);
        else if (iid == __uuidof(ITfKeyEventSink)) *object = static_cast<ITfKeyEventSink*>(this);
        else if (iid == __uuidof(ITfCompositionSink)) *object = static_cast<ITfCompositionSink*>(this);
        else if (iid == __uuidof(ITfThreadMgrEventSink)) *object = static_cast<ITfThreadMgrEventSink*>(this);
        else return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return AddReference(); }
    STDMETHODIMP_(ULONG) Release() override { return ReleaseReference(this); }

    STDMETHODIMP Activate(ITfThreadMgr* manager, TfClientId id) override { return ActivateEx(manager, id, 0); }
    STDMETHODIMP ActivateEx(ITfThreadMgr* manager, TfClientId id, DWORD flags) override {
        if (flags & TF_TMAE_SECUREMODE) return E_ACCESSDENIED;
        allowPopup_ = !(flags & TF_TMAE_UIELEMENTENABLEDONLY);
        if (FAILED(manager->QueryInterface(IID_PPV_ARGS(&keys_)))) return E_NOINTERFACE;
        auto hr = keys_->AdviseKeyEventSink(id, this, TRUE);
        if (FAILED(hr)) { keys_.Reset(); return hr; }
        id_ = id;
        manager->QueryInterface(IID_PPV_ARGS(&source_));
        if (source_) source_->AdviseSink(__uuidof(ITfThreadMgrEventSink),
            static_cast<ITfThreadMgrEventSink*>(this), &focusCookie_);
        return S_OK;
    }

    STDMETHODIMP Deactivate() override {
        FinishOnFocusChange();
        if (source_ && focusCookie_ != TF_INVALID_COOKIE) source_->UnadviseSink(focusCookie_);
        focusCookie_ = TF_INVALID_COOKIE;
        source_.Reset();
        if (keys_) keys_->UnadviseKeyEventSink(id_);
        keys_.Reset();
        id_ = TF_CLIENTID_NULL;
        return S_OK;
    }

    STDMETHODIMP OnSetFocus(BOOL foreground) override {
        if (!foreground) FinishOnFocusChange();
        return S_OK;
    }
    STDMETHODIMP OnInitDocumentMgr(ITfDocumentMgr*) override { return S_OK; }
    STDMETHODIMP OnUninitDocumentMgr(ITfDocumentMgr*) override { return S_OK; }
    STDMETHODIMP OnSetFocus(ITfDocumentMgr*, ITfDocumentMgr*) override {
        FinishOnFocusChange();
        return S_OK;
    }
    STDMETHODIMP OnPushContext(ITfContext*) override { return S_OK; }
    STDMETHODIMP OnPopContext(ITfContext* context) override {
        if (context == context_.Get()) FinishOnFocusChange();
        return S_OK;
    }

    STDMETHODIMP OnTestKeyDown(ITfContext* context, WPARAM key, LPARAM data, BOOL* eaten) override {
        *eaten = WantsKey(context, key, data);
        return S_OK;
    }
    STDMETHODIMP OnKeyDown(ITfContext* context, WPARAM key, LPARAM data, BOOL* eaten) override {
        *eaten = FALSE;
        try {
            if (composition_ && context != context_.Get()) FinishOnFocusChange();
            if (!WantsKey(context, key, data)) {
                if (context == context_.Get() && composition_) {
                    Edit(context, TF_ES_SYNC, [this](TfEditCookie cookie) { return Finish(cookie, true); });
                }
                return S_OK;
            }
            const auto hr = Edit(context, TF_ES_SYNC, [&](TfEditCookie cookie) {
                if (Sensitive(context, cookie)) return S_FALSE;
                if (key == VK_KANJI || (key == VK_SPACE && Down(VK_CONTROL))) {
                    if (composition_) {
                        const auto finish = Finish(cookie, true);
                        if (FAILED(finish)) return finish;
                    }
                    japanese_ = !japanese_;
                    return S_OK;
                }
                return HandleKey(context, cookie, key, data);
            });
            *eaten = hr == S_OK;
            return S_OK;
        } catch (...) { return E_FAIL; }
    }
    STDMETHODIMP OnTestKeyUp(ITfContext*, WPARAM, LPARAM, BOOL* eaten) override { *eaten = FALSE; return S_OK; }
    STDMETHODIMP OnKeyUp(ITfContext*, WPARAM, LPARAM, BOOL* eaten) override { *eaten = FALSE; return S_OK; }
    STDMETHODIMP OnPreservedKey(ITfContext*, REFGUID, BOOL* eaten) override { *eaten = FALSE; return S_OK; }

    STDMETHODIMP OnCompositionTerminated(TfEditCookie, ITfComposition* composition) override {
        if (composition == composition_.Get()) Reset();
        return S_OK;
    }

private:
    static bool Down(int key) { return GetKeyState(key) < 0; }

    static wchar_t Character(WPARAM key, LPARAM data) {
        BYTE state[256];
        wchar_t text[8]{};
        if (!GetKeyboardState(state)) return 0;
        const auto scan = (static_cast<UINT>(data) >> 16) & 0xff;
        return ToUnicodeEx(static_cast<UINT>(key), scan, state, text, 8, 4, GetKeyboardLayout(0)) == 1
            ? text[0] : 0;
    }

    bool WantsKey(ITfContext* context, WPARAM key, LPARAM data) const {
        if (!context || CompartmentSet(context, GUID_COMPARTMENT_KEYBOARD_DISABLED) ||
            CompartmentSet(context, GUID_COMPARTMENT_EMPTYCONTEXT)) return false;
        if (Down(VK_MENU) || Down(VK_LWIN) || Down(VK_RWIN)) return false;
        if (key == VK_KANJI || (key == VK_SPACE && Down(VK_CONTROL))) return true;
        if (!japanese_ || Down(VK_CONTROL)) return false;
        if (composition_ && context == context_.Get()) {
            switch (key) {
            case VK_SPACE: case VK_RETURN: case VK_ESCAPE: case VK_BACK:
            case VK_F6: case VK_F7: case VK_TAB: return true;
            case VK_UP: case VK_DOWN:
            case VK_LEFT: case VK_RIGHT: case VK_HOME: case VK_END: case VK_DELETE: return true;
            }
        }
        const auto c = Character(key, data);
        return (c >= L'a' && c <= L'z') || (c >= L'A' && c <= L'Z') ||
            (composition_ && c >= L'0' && c <= L'9') ||
            (c != 0 && std::wstring_view(L"-,.[]/~!?'").find(c) != std::wstring_view::npos);
    }

    HRESULT Edit(ITfContext* context, DWORD flags, std::function<HRESULT(TfEditCookie)> action) const {
        ComPtr<ITfEditSession> session;
        session.Attach(new EditSession(std::move(action)));
        HRESULT result = E_FAIL;
        const auto hr = context->RequestEditSession(id_, session.Get(), flags | TF_ES_READWRITE, &result);
        return FAILED(hr) ? hr : result;
    }

    HRESULT Start(ITfContext* context, TfEditCookie cookie) {
        ComPtr<ITfInsertAtSelection> insert;
        ComPtr<ITfContextComposition> compositions;
        ComPtr<ITfRange> range;
        auto hr = context->QueryInterface(IID_PPV_ARGS(&insert));
        if (SUCCEEDED(hr)) hr = context->QueryInterface(IID_PPV_ARGS(&compositions));
        if (SUCCEEDED(hr)) hr = insert->InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, nullptr, 0, &range);
        if (SUCCEEDED(hr)) hr = compositions->StartComposition(cookie, range.Get(), this, &composition_);
        if (SUCCEEDED(hr) && composition_) context_ = context;
        else if (SUCCEEDED(hr)) hr = E_FAIL;
        return hr;
    }

    HRESULT Display(TfEditCookie cookie, const std::wstring& text, RECT* location = nullptr) {
        ComPtr<ITfRange> range;
        auto hr = composition_->GetRange(&range);
        if (SUCCEEDED(hr)) hr = range->SetText(cookie, 0, text.c_str(), static_cast<LONG>(text.size()));
        if (FAILED(hr)) return hr;
        if (location) {
            ComPtr<ITfContextView> view;
            BOOL clipped{};
            if (SUCCEEDED(context_->GetActiveView(&view)))
                view->GetTextExt(cookie, range.Get(), location, &clipped);
        }
        range->Collapse(cookie, TF_ANCHOR_END);
        TF_SELECTION selection{range.Get(), {TF_AE_NONE, FALSE}};
        context_->SetSelection(cookie, 1, &selection);
        return S_OK;
    }

    HRESULT Finish(TfEditCookie cookie, bool commit) {
        const auto reading = yy::Romanize(raw_).Text(true);
        std::wstring text = committed_ + (commit ? reading : L"");
        if (commit && selecting_ && !candidates_.empty()) {
            const auto& candidate = candidates_[index_];
            text = committed_ + candidate.text + reading.substr(candidate.consumed);
        }
        const auto hr = Display(cookie, text);
        if (FAILED(hr)) return hr;
        if (commit && selecting_ && !candidates_.empty() && learning_) yy::Learn(candidates_[index_]);
        auto composition = composition_;
        const auto end = composition->EndComposition(cookie);
        if (SUCCEEDED(end)) Reset();
        return end;
    }

    void FinishOnFocusChange() {
        HidePopup();
        if (!composition_ || !context_) return;
        try {
            auto composition = composition_;
            Edit(context_.Get(), TF_ES_ASYNCDONTCARE,
                [composition](TfEditCookie cookie) { return composition->EndComposition(cookie); });
        } catch (...) {}
        Reset();
    }

    HRESULT HandleKey(ITfContext* context, TfEditCookie cookie, WPARAM key, LPARAM data) {
        if (key == VK_ESCAPE) {
            if (!selecting_) return Finish(cookie, false);
            selecting_ = false;
            candidates_.clear();
        } else if (key == VK_RETURN) {
            auto reading = yy::Romanize(raw_).Text(true);
            if (!selecting_ || candidates_[index_].consumed >= reading.size()) return Finish(cookie, true);
            const auto& candidate = candidates_[index_];
            if (learning_) yy::Learn(candidate);
            committed_ += candidate.text;
            raw_ = reading.substr(candidate.consumed);
            selecting_ = false;
            candidates_.clear();
        } else if (key == VK_LEFT || key == VK_RIGHT || key == VK_HOME || key == VK_END || key == VK_DELETE ||
            ((key == VK_UP || key == VK_DOWN) && !selecting_)) {
            const auto hr = Finish(cookie, true);
            return FAILED(hr) ? hr : S_FALSE;
        }
        else if (key == VK_F6 || key == VK_F7) {
            auto text = yy::Romanize(raw_).Text(true);
            if (key == VK_F7) text = yy::Katakana(std::move(text));
            candidates_ = {{std::move(text), L"", yy::Romanize(raw_).Text(true).size()}};
            selecting_ = true;
            predicting_ = false;
            learning_ = false;
            index_ = 0;
        } else if (key == VK_SPACE || key == VK_TAB || key == VK_UP || key == VK_DOWN) {
            const bool predict = key == VK_TAB;
            if (!selecting_ || (predict && !predicting_)) {
                yy::OpenDictionary(instance);
                candidates_ = yy::Convert(yy::Romanize(raw_).Text(true), predict, true);
                index_ = 0;
                selecting_ = !candidates_.empty();
                predicting_ = predict;
                learning_ = true;
            } else {
                const size_t count = candidates_.size();
                const bool previous = key == VK_UP || Down(VK_SHIFT);
                index_ = (index_ + (previous ? count - 1 : 1)) % count;
            }
        } else if (key == VK_BACK) {
            if (!selecting_ && !raw_.empty()) raw_.pop_back();
            if (raw_.empty()) return Finish(cookie, false);
            selecting_ = false;
            candidates_.clear();
        } else {
            if (composition_ && (selecting_ || raw_.size() >= 256)) {
                const auto hr = Finish(cookie, true);
                if (FAILED(hr)) return hr;
            }
            if (!composition_) {
                const auto hr = Start(context, cookie);
                if (FAILED(hr)) return hr;
            }
            raw_ += Character(key, data);
        }

        auto reading = yy::Romanize(raw_).Text(selecting_);
        RECT location{};
        const auto text = selecting_
            ? candidates_[index_].text + reading.substr(candidates_[index_].consumed)
            : reading;
        const auto hr = Display(cookie, committed_ + text, selecting_ ? &location : nullptr);
        if (SUCCEEDED(hr) && selecting_ && allowPopup_) ShowPopup(location);
        else HidePopup();
        return hr;
    }

    void Reset() {
        raw_.clear();
        committed_.clear();
        candidates_.clear();
        composition_.Reset();
        context_.Reset();
        index_ = 0;
        selecting_ = false;
        HidePopup();
    }

    void HidePopup() {
        if (popup_) DestroyWindow(popup_);
        if (font_) DeleteObject(font_);
        popup_ = nullptr;
        font_ = nullptr;
    }

    void ShowPopup(RECT location) {
        if (IsRectEmpty(&location) && location.left == 0 && location.bottom == 0) {
            POINT caret{};
            if (!GetCursorPos(&caret)) return;
            location = {caret.x, caret.y, caret.x + 1, caret.y + 1};
        }
        if (!popup_) {
            popup_ = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                L"STATIC", L"", WS_POPUP | WS_BORDER | SS_NOPREFIX | SS_LEFTNOWORDWRAP,
                0, 0, 0, 0, nullptr, nullptr, instance, nullptr);
            if (!popup_) return;
            HDC dc = GetDC(popup_);
            const auto dpi = dc ? GetDeviceCaps(dc, LOGPIXELSY) : 96;
            if (dc) ReleaseDC(popup_, dc);
            font_ = CreateFontW(-MulDiv(11, dpi, 72), 0, 0, 0, FW_NORMAL, FALSE, FALSE,
                FALSE, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, L"Yu Gothic UI");
            if (font_) SendMessageW(popup_, WM_SETFONT, reinterpret_cast<WPARAM>(font_), FALSE);
        }
        const auto first = index_ / 8 * 8;
        const auto last = std::min(first + 8, candidates_.size());
        std::wstring list;
        for (size_t i = first; i < last; ++i) {
            auto item = candidates_[i].text;
            if (item.size() > 42) item = item.substr(0, 41) + L"…";
            list += (i == index_ ? L" ▶ " : L"     ") + item + L"\r\n";
        }
        list += L"  " + std::to_wstring(index_ + 1) + L" / " + std::to_wstring(candidates_.size());
        SetWindowTextW(popup_, list.c_str());

        RECT measure{0, 0, 100, 0};
        if (HDC dc = GetDC(popup_)) {
            const auto old = font_ ? SelectObject(dc, font_) : nullptr;
            DrawTextW(dc, list.c_str(), -1, &measure, DT_CALCRECT | DT_NOPREFIX);
            if (old) SelectObject(dc, old);
            ReleaseDC(popup_, dc);
        }
        const auto width = measure.right + 20;
        const auto height = measure.bottom + 8;
        MONITORINFO monitor{sizeof(MONITORINFO)};
        auto x = location.left;
        auto y = location.bottom + 2;
        if (GetMonitorInfoW(MonitorFromRect(&location, MONITOR_DEFAULTTONEAREST), &monitor)) {
            x = std::max(monitor.rcWork.left, std::min(x, monitor.rcWork.right - width));
            if (y + height > monitor.rcWork.bottom) y = std::max(monitor.rcWork.top, location.top - height - 2);
        }
        SetWindowPos(popup_, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }

    TfClientId id_{TF_CLIENTID_NULL};
    DWORD focusCookie_{TF_INVALID_COOKIE};
    ComPtr<ITfKeystrokeMgr> keys_;
    ComPtr<ITfSource> source_;
    ComPtr<ITfComposition> composition_;
    ComPtr<ITfContext> context_;
    std::wstring raw_;
    std::wstring committed_;
    std::vector<yy::Candidate> candidates_;
    size_t index_{};
    bool japanese_{true}, selecting_{}, predicting_{}, learning_{true}, allowPopup_{true};
    HWND popup_{};
    HFONT font_{};
};

class Factory final : public IClassFactory, private Lifetime {
public:
    STDMETHODIMP QueryInterface(REFIID iid, void** object) override {
        *object = nullptr;
        if (iid != IID_IUnknown && iid != IID_IClassFactory) return E_NOINTERFACE;
        *object = static_cast<IClassFactory*>(this);
        AddRef();
        return S_OK;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return AddReference(); }
    STDMETHODIMP_(ULONG) Release() override { return ReleaseReference(this); }
    STDMETHODIMP CreateInstance(IUnknown* outer, REFIID iid, void** object) override {
        *object = nullptr;
        if (outer) return CLASS_E_NOAGGREGATION;
        auto service = new (std::nothrow) Service();
        if (!service) return E_OUTOFMEMORY;
        const auto hr = service->QueryInterface(iid, object);
        service->Release();
        return hr;
    }
    STDMETHODIMP LockServer(BOOL lock) override {
        if (lock) ++objects;
        else --objects;
        return S_OK;
    }
};

std::wstring RegistrationKey() {
    wchar_t id[40]{};
    StringFromGUID2(serviceId, id, 40);
    return std::wstring(L"Software\\Classes\\CLSID\\") + id;
}

HRESULT RegisterCom() {
    wchar_t filename[32768]{};
    const DWORD length = GetModuleFileNameW(instance, filename, 32768);
    if (length == 0 || length == 32768) return E_FAIL;
    const auto key = RegistrationKey() + L"\\InprocServer32";
    auto result = RegSetKeyValueW(HKEY_LOCAL_MACHINE, key.c_str(), nullptr, REG_SZ,
        filename, (length + 1) * sizeof(wchar_t));
    if (result == ERROR_SUCCESS) {
        constexpr auto apartment = L"Apartment";
        result = RegSetKeyValueW(HKEY_LOCAL_MACHINE, key.c_str(), L"ThreadingModel", REG_SZ,
            apartment, 10 * sizeof(wchar_t));
    }
    return HRESULT_FROM_WIN32(result);
}

#ifdef _WIN64
HRESULT RegisterProfile(bool install) {
    ComPtr<ITfInputProcessorProfiles> profiles;
    ComPtr<ITfCategoryMgr> categories;
    auto hr = CoCreateInstance(CLSID_TF_InputProcessorProfiles, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&profiles));
    if (SUCCEEDED(hr))
        hr = CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&categories));
    if (FAILED(hr)) return hr;
    if (!install) {
        categories->UnregisterCategory(serviceId, GUID_TFCAT_TIP_KEYBOARD, serviceId);
        profiles->RemoveLanguageProfile(serviceId, japanese, profileId);
        return profiles->Unregister(serviceId);
    }
    hr = profiles->Register(serviceId);
    if (FAILED(hr)) return hr;
    hr = profiles->AddLanguageProfile(serviceId, japanese, profileId, title, ARRAYSIZE(title) - 1, nullptr, 0, 0);
    if (SUCCEEDED(hr)) hr = categories->RegisterCategory(serviceId, GUID_TFCAT_TIP_KEYBOARD, serviceId);
    if (FAILED(hr)) profiles->Unregister(serviceId);
    return hr;
}
#endif
}

BOOL APIENTRY DllMain(HINSTANCE module, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) instance = module;
    return TRUE;
}

STDAPI DllGetClassObject(REFCLSID clsid, REFIID iid, void** object) {
    *object = nullptr;
    if (clsid != serviceId) return CLASS_E_CLASSNOTAVAILABLE;
    auto factory = new (std::nothrow) Factory();
    if (!factory) return E_OUTOFMEMORY;
    const auto hr = factory->QueryInterface(iid, object);
    factory->Release();
    return hr;
}

STDAPI DllCanUnloadNow() { return objects == 0 ? S_OK : S_FALSE; }

STDAPI DllRegisterServer() {
    const auto init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    if (FAILED(init) && init != RPC_E_CHANGED_MODE) return init;
    auto hr = RegisterCom();
#ifdef _WIN64
    if (SUCCEEDED(hr)) hr = RegisterProfile(true);
#endif
    if (FAILED(hr)) RegDeleteTreeW(HKEY_LOCAL_MACHINE, RegistrationKey().c_str());
    if (SUCCEEDED(init)) CoUninitialize();
    return hr;
}

STDAPI DllUnregisterServer() {
    const auto init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
#ifdef _WIN64
    if (SUCCEEDED(init) || init == RPC_E_CHANGED_MODE) RegisterProfile(false);
#endif
    const auto result = RegDeleteTreeW(HKEY_LOCAL_MACHINE, RegistrationKey().c_str());
    if (SUCCEEDED(init)) CoUninitialize();
    return result == ERROR_FILE_NOT_FOUND ? S_OK : HRESULT_FROM_WIN32(result);
}
