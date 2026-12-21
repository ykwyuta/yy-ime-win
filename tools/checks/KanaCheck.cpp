#include "../../src/Ime/Kana.h"
#include <algorithm>
#include <cassert>
#include <cstdio>
#include <unknwn.h>

int main() {
    assert(yy::OpenDictionary(nullptr));
    assert(yy::Romanize(L"gakkou").Text(true) == L"がっこう");
    assert(yy::Romanize(L"konnnichiha").Text(true) == L"こんにちは");
    assert(yy::Romanize(L"hon").Text(true) == L"ほん");
    assert(yy::Romanize(L"matcha").Text(true) == L"まっちゃ");
    assert(yy::Katakana(yy::Romanize(L"fairu").Text(true)) == L"ファイル");

    for (const auto& [reading, expected] : {
        std::pair{L"きょうはいいてんきですね", L"今日はいい天気ですね"},
        std::pair{L"わたしはがくせいです", L"私は学生です"},
        std::pair{L"にほんごをにゅうりょくする", L"日本語を入力する"},
        std::pair{L"あしたのかいぎにしゅっせきします", L"明日の会議に出席します"},
        std::pair{L"とうきょうとっきょきょかきょく", L"東京特許許可局"},
        std::pair{L"だい3かい", L"第3回"}
    }) {
        const auto options = yy::Convert(reading, false, false);
        const auto end = options.begin() + std::min(options.size(), size_t{3});
        assert(std::any_of(options.begin(), end, [&](const auto& item) { return item.text == expected; }));
    }
    const auto partial = yy::Convert(L"きょうはあめ", false, false);
    assert(std::any_of(partial.begin(), partial.end(), [](const auto& item) {
        return item.text == L"今日" && item.consumed == 3;
    }));
    const auto predicted = yy::Convert(L"ありがとうご", true, false);
    assert(std::any_of(predicted.begin(), predicted.end(), [](const auto& item) {
        return item.text.starts_with(L"ありがとうござ");
    }));

    const auto library = LoadLibraryW(L".\\YyIme.dll");
    assert(library);
    const auto factoryFn = reinterpret_cast<HRESULT (STDAPICALLTYPE*)(REFCLSID, REFIID, void**)>(
        GetProcAddress(library, "DllGetClassObject"));
    const auto canUnload = reinterpret_cast<HRESULT (STDAPICALLTYPE*)()>(
        GetProcAddress(library, "DllCanUnloadNow"));
    assert(factoryFn && canUnload);
    constexpr GUID id{0xfef464e5, 0xe45c, 0x465d, {0x96, 0x49, 0xf2, 0x1c, 0xe7, 0x64, 0xb0, 0xe6}};
    IClassFactory* factory = nullptr;
    IUnknown* service = nullptr;
    assert(factoryFn(id, __uuidof(IClassFactory), reinterpret_cast<void**>(&factory)) == S_OK);
    assert(factory->CreateInstance(nullptr, __uuidof(IUnknown), reinterpret_cast<void**>(&service)) == S_OK);
    assert(canUnload() == S_FALSE);
    service->Release();
    factory->Release();
    assert(canUnload() == S_OK);
    FreeLibrary(library);
    puts("Native dictionary and TSF class checks passed.");
}
