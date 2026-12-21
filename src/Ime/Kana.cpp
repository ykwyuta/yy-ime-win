#include "Kana.h"

#include <algorithm>
#include <cstdint>
#include <map>
#include <mutex>
#include <queue>
#include <unordered_map>
#include <unordered_set>
#include <cstring>
#include <climits>

namespace yy {
namespace {
const auto roman = [] {
    std::map<std::wstring, std::wstring> table;
    const auto row = [&](std::wstring stem, std::wstring values) {
        size_t start = 0;
        for (const auto vowel : std::wstring_view(L"aiueo")) {
            const auto end = values.find(L' ', start);
            table.emplace(stem + vowel, values.substr(start, end - start));
            start = end + 1;
        }
    };
    // Same keyboard mappings as Android yy-ime.
    row(L"", L"あ い う え お");
    row(L"k", L"か き く け こ");
    row(L"c", L"か し く せ こ");
    row(L"s", L"さ し す せ そ");
    row(L"t", L"た ち つ て と");
    row(L"n", L"な に ぬ ね の");
    row(L"h", L"は ひ ふ へ ほ");
    row(L"m", L"ま み む め も");
    row(L"y", L"や い ゆ いぇ よ");
    row(L"r", L"ら り る れ ろ");
    row(L"w", L"わ うぃ う うぇ を");
    row(L"g", L"が ぎ ぐ げ ご");
    row(L"z", L"ざ じ ず ぜ ぞ");
    row(L"j", L"じゃ じ じゅ じぇ じょ");
    row(L"d", L"だ ぢ づ で ど");
    row(L"b", L"ば び ぶ べ ぼ");
    row(L"p", L"ぱ ぴ ぷ ぺ ぽ");
    row(L"f", L"ふぁ ふぃ ふ ふぇ ふぉ");
    row(L"v", L"ゔぁ ゔぃ ゔ ゔぇ ゔぉ");
    row(L"q", L"くぁ くぃ く くぇ くぉ");
    row(L"sh", L"しゃ し しゅ しぇ しょ");
    row(L"ch", L"ちゃ ち ちゅ ちぇ ちょ");
    row(L"ts", L"つぁ つぃ つ つぇ つぉ");
    row(L"th", L"てゃ てぃ てゅ てぇ てょ");
    row(L"dh", L"でゃ でぃ でゅ でぇ でょ");
    row(L"fy", L"ふゃ ふぃ ふゅ ふぇ ふょ");
    row(L"tw", L"とぁ とぃ とぅ とぇ とぉ");
    row(L"dw", L"どぁ どぃ どぅ どぇ どぉ");
    row(L"wh", L"うぁ うぃ う うぇ うぉ");
    row(L"vy", L"ゔゃ ゔぃ ゔゅ ゔぇ ゔょ");
    for (const auto& [stem, kana] : std::map<std::wstring, std::wstring>{
        {L"ky", L"き"}, {L"gy", L"ぎ"}, {L"sy", L"し"}, {L"zy", L"じ"},
        {L"jy", L"じ"}, {L"ty", L"ち"}, {L"cy", L"ち"}, {L"dy", L"ぢ"},
        {L"ny", L"に"}, {L"hy", L"ひ"}, {L"by", L"び"}, {L"py", L"ぴ"},
        {L"my", L"み"}, {L"ry", L"り"}
    }) {
        row(stem, kana + L"ゃ " + kana + L"ぃ " + kana + L"ゅ " + kana + L"ぇ " + kana + L"ょ");
    }
    for (const auto stem : {std::wstring(L"x"), std::wstring(L"l")}) {
        row(stem, L"ぁ ぃ ぅ ぇ ぉ");
        row(stem + L"y", L"ゃ ぃ ゅ ぇ ょ");
        table[stem + L"tu"] = table[stem + L"tsu"] = L"っ";
        table[stem + L"wa"] = L"ゎ";
        table[stem + L"ka"] = L"ゕ";
        table[stem + L"ke"] = L"ゖ";
    }
    table.insert({
        {L"nn", L"ん"}, {L"xn", L"ん"}, {L"n'", L"ん"}, {L"-", L"ー"},
        {L",", L"、"}, {L".", L"。"}, {L"[", L"「"}, {L"]", L"」"}, {L"/", L"・"},
        {L"~", L"〜"}, {L"!", L"！"}, {L"?", L"？"}
    });
    return table;
}();

int Encode(wchar_t c) {
    if (c == L'ー') return 0xa0;
    return (c >= L'ぁ' && c <= L'ゞ') ? c - 0x3040 : -1;
}

struct Token {
    int index, left, right, cost;
};

// Read-only memory mapping of the existing yy-ime YYD1 dictionary.
struct Dictionary {
    const unsigned char* data{};
    size_t keys{}, keyOffsets{40}, tokenOffsets{}, surfaceOffsets{}, tokenData{};
    size_t rows{}, columns{}, matrix{}, keyBlob{}, surfaceBlob{}, columnCount{};

    ~Dictionary() { if (data) UnmapViewOfFile(data); }

    uint32_t U32(size_t pos) const {
        uint32_t value;
        memcpy(&value, data + pos, sizeof(value));
        return value;
    }
    int U16(size_t pos) const { return data[pos] | (data[pos + 1] << 8); }

    bool Open(const std::wstring& path) {
        HANDLE file = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
            OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (file == INVALID_HANDLE_VALUE) return false;
        LARGE_INTEGER size{};
        GetFileSizeEx(file, &size);
        HANDLE mapping = CreateFileMappingW(file, nullptr, PAGE_READONLY, 0, 0, nullptr);
        CloseHandle(file);
        if (!mapping) return false;
        data = static_cast<const unsigned char*>(MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0));
        CloseHandle(mapping);
        if (!data || size.QuadPart < 40 || U32(0) != 0x31445959) return false;
        keys = U32(4);
        const uint64_t tokens = U32(8), ids = U32(20), rowCount = U32(24);
        columnCount = U32(28);
        const uint64_t end = 40 + 8ull * (keys + 1ull) + 4 * (tokens + 1)
            + 6 * tokens + 4 * ids + 2 * rowCount * columnCount + U32(12) + U32(16);
        if (end != static_cast<uint64_t>(size.QuadPart)) return false;
        tokenOffsets = keyOffsets + 4 * (keys + 1);
        surfaceOffsets = tokenOffsets + 4 * (keys + 1);
        tokenData = surfaceOffsets + 4 * (static_cast<size_t>(tokens) + 1);
        rows = tokenData + 6 * static_cast<size_t>(tokens);
        columns = rows + 2 * static_cast<size_t>(ids);
        matrix = columns + 2 * static_cast<size_t>(ids);
        keyBlob = matrix + 2 * static_cast<size_t>(rowCount) * columnCount;
        surfaceBlob = keyBlob + U32(12);
        return true;
    }

    int Connection(int right, int left) const {
        return U16(matrix + 2 * (U16(rows + 2 * right) * columnCount + U16(columns + 2 * left)));
    }
    size_t Offset(size_t table, size_t index) const { return U32(table + 4 * index); }

    size_t LowerBound(size_t lo, size_t hi, size_t depth, int value) const {
        while (lo < hi) {
            const auto mid = lo + (hi - lo) / 2;
            const auto at = Offset(keyOffsets, mid) + depth;
            const int current = at < Offset(keyOffsets, mid + 1) ? data[keyBlob + at] : -1;
            if (current < value) lo = mid + 1;
            else hi = mid;
        }
        return lo;
    }

    template<class Visit>
    std::pair<size_t, size_t> Prefixes(std::wstring_view reading, Visit visit) const {
        size_t lo = 0, hi = keys;
        for (size_t i = 0; i < reading.size(); ++i) {
            const int b = Encode(reading[i]);
            if (b < 0) return {};
            lo = LowerBound(lo, hi, i, b);
            hi = LowerBound(lo, hi, i, b + 1);
            if (lo == hi) break;
            if (Offset(keyOffsets, lo + 1) - Offset(keyOffsets, lo) == i + 1) visit(lo, i + 1);
        }
        return {lo, hi};
    }

    Token At(size_t token) const {
        const size_t at = tokenData + 6 * token;
        return {static_cast<int>(token), U16(at), U16(at + 2), U16(at + 4)};
    }

    template<class Visit>
    void Tokens(size_t key, size_t limit, Visit visit) const {
        const auto first = Offset(tokenOffsets, key);
        const auto last = std::min(first + limit, Offset(tokenOffsets, key + 1));
        for (auto token = first; token < last; ++token) visit(At(token));
    }

    std::wstring ReadingAt(size_t key) const {
        std::wstring text;
        for (auto i = Offset(keyOffsets, key); i < Offset(keyOffsets, key + 1); ++i) {
            const auto value = data[keyBlob + i];
            text += value == 0xa0 ? L'ー' : static_cast<wchar_t>(value + 0x3040);
        }
        return text;
    }

    std::wstring Surface(int token, std::wstring_view fallback) const {
        if (token < 0) return std::wstring(fallback);
        const auto first = Offset(surfaceOffsets, token);
        const int bytes = static_cast<int>(Offset(surfaceOffsets, token + 1) - first);
        if (!bytes) return std::wstring(fallback);
        const auto* utf8 = reinterpret_cast<const char*>(data + surfaceBlob + first);
        std::wstring text(MultiByteToWideChar(CP_UTF8, 0, utf8, bytes, nullptr, 0), L'\0');
        MultiByteToWideChar(CP_UTF8, 0, utf8, bytes, text.data(), static_cast<int>(text.size()));
        return text;
    }
};

Dictionary dictionary;
std::once_flag dictionaryOnce;
bool dictionaryReady{};
constexpr auto historyKey = L"Software\\YY IME\\ConversionHistory";

std::wstring HistorySlot(std::wstring_view reading) {
    unsigned slot = 0;
    for (const auto c : reading) slot = slot * 31 + c;
    return std::to_wstring(slot % 2048);
}

std::wstring Learned(const std::wstring& reading) {
    wchar_t value[512]{};
    DWORD bytes = sizeof(value);
    if (RegGetValueW(HKEY_CURRENT_USER, historyKey, HistorySlot(reading).c_str(),
        RRF_RT_REG_SZ, nullptr, value, &bytes) != ERROR_SUCCESS) return {};
    const auto pair = std::wstring_view(value);
    return pair.starts_with(reading + L'\t') ? std::wstring(pair.substr(reading.size() + 1)) : L"";
}

struct Node {
    size_t start, end;
    int left, right, cost, token, best;
};

std::vector<std::wstring> Best(const std::wstring& reading) {
    const auto n = reading.size();
    std::vector<std::vector<Node>> ending(n + 1);
    ending[0].push_back({0, 0, 0, 0, 0, -1, 0});
    for (size_t i = 0; i < n; ++i) {
        if (ending[i].empty()) continue;
        std::unordered_map<int, int> incoming;
        for (const auto& node : ending[i]) {
            const auto [it, inserted] = incoming.try_emplace(node.right, node.best);
            if (!inserted) it->second = std::min(it->second, node.best);
        }
        std::unordered_map<int, int> leftCosts;
        const auto add = [&](size_t len, int left, int right, int cost, int token) {
            const auto [it, inserted] = leftCosts.try_emplace(left, INT_MAX);
            if (inserted) {
                for (const auto& [id, best] : incoming)
                    it->second = std::min(it->second, best + dictionary.Connection(id, left));
            }
            ending[i + len].push_back({i, i + len, left, right, cost, token, it->second + cost});
        };
        dictionary.Prefixes(std::wstring_view(reading).substr(i), [&](size_t key, size_t len) {
            dictionary.Tokens(key, 40, [&](Token t) { add(len, t.left, t.right, t.cost, t.index); });
        });
        size_t end = i + 1;
        if (Encode(reading[i]) < 0) {
            while (end < n && Encode(reading[end]) < 0) ++end;
        }
        const auto id = iswdigit(reading[i]) ? 2043 : 1851;
        add(end - i, id, id, Encode(reading[i]) < 0 ? 3000 : 12000, -1);
    }

    struct Path { const Node* node; size_t next; int cost, estimate; };
    const Node eos{n, n, 0, 0, 0, -1, 0};
    std::vector<Path> paths{{&eos, 0, 0, 0}};
    const auto worse = [&](size_t a, size_t b) { return paths[a].estimate > paths[b].estimate; };
    std::priority_queue<size_t, std::vector<size_t>, decltype(worse)> queue(worse);
    queue.push(0);
    std::vector<std::wstring> results;
    for (int step = 0; !queue.empty() && results.size() < 6 && step < 600; ++step) {
        const auto current = queue.top();
        const auto path = paths[current];
        queue.pop();
        if (path.node == &ending[0][0]) {
            std::wstring text;
            for (size_t p = path.next; p != 0; p = paths[p].next) {
                const auto node = paths[p].node;
                text += dictionary.Surface(node->token,
                    std::wstring_view(reading).substr(node->start, node->end - node->start));
            }
            if (std::find(results.begin(), results.end(), text) == results.end())
                results.push_back(std::move(text));
            continue;
        }
        for (const auto& prev : ending[path.node->start]) {
            const auto cost = path.cost + path.node->cost + dictionary.Connection(prev.right, path.node->left);
            paths.push_back({&prev, current, cost, prev.best + cost});
            queue.push(paths.size() - 1);
        }
    }
    return results;
}
}

std::wstring Reading::Text(bool flush) const {
    return kana + (flush && pending == L"n" ? L"ん" : pending);
}

Reading Romanize(std::wstring_view keys) {
    Reading result;
    for (auto c : keys) {
        if (c >= L'A' && c <= L'Z') c += L'a' - L'A';
        result.pending += c;
        while (!result.pending.empty()) {
            const auto it = roman.lower_bound(result.pending);
            if (it != roman.end() && it->first == result.pending) {
                result.kana += it->second;
                result.pending.clear();
                break;
            }
            if (it != roman.end() && it->first.starts_with(result.pending)) break;
            const auto first = result.pending.front();
            if (result.pending.size() >= 2 && first == result.pending[1] &&
                first >= L'a' && first <= L'z' && first != L'n') result.kana += L'っ';
            else if (first == L'n') result.kana += L'ん';
            else if (result.pending.starts_with(L"tc")) result.kana += L'っ';
            else result.kana += first;
            result.pending.erase(0, 1);
        }
    }
    return result;
}

std::wstring Katakana(std::wstring text) {
    for (auto& c : text) {
        if ((c >= L'ぁ' && c <= L'ゖ') || (c >= L'ゝ' && c <= L'ゞ')) c += 0x60;
    }
    return text;
}

bool OpenDictionary(HINSTANCE module) {
    std::call_once(dictionaryOnce, [module] {
        std::wstring path(32768, L'\0');
        const auto length = GetModuleFileNameW(module, path.data(), static_cast<DWORD>(path.size()));
        if (length == 0 || length == path.size()) return;
        path.resize(length);
        path = path.substr(0, path.find_last_of(L"\\/") + 1) + L"dictionary.bin";
        dictionaryReady = dictionary.Open(path);
    });
    return dictionaryReady;
}

std::vector<Candidate> Convert(const std::wstring& reading, bool predict, bool learn) {
    std::vector<Candidate> result;
    std::unordered_set<std::wstring> seen;
    const auto add = [&](std::wstring text, const std::wstring& source, size_t consumed) {
        if (!text.empty() && seen.insert(text).second)
            result.push_back({std::move(text), source, consumed});
    };
    if (reading.empty()) return result;
    if (learn) add(Learned(reading), reading, reading.size());
    std::vector<std::pair<size_t, size_t>> prefixes;
    if (dictionaryReady) {
        auto best = Best(reading);
        for (size_t i = 0; i < std::min(best.size(), size_t{2}); ++i) add(best[i], reading, reading.size());
        const auto [lo, hi] = dictionary.Prefixes(reading, [&](size_t key, size_t len) {
            prefixes.emplace_back(key, len);
        });
        if (predict && reading.size() >= 2) {
            std::priority_queue<std::pair<int, size_t>> top;
            for (auto key = lo; key < std::min(hi, lo + 6000); ++key) {
                const auto first = dictionary.At(dictionary.Offset(dictionary.tokenOffsets, key));
                top.emplace(first.cost, key);
                if (top.size() > 6) top.pop();
            }
            std::vector<size_t> keys;
            for (; !top.empty(); top.pop()) keys.push_back(top.top().second);
            for (auto it = keys.rbegin(); it != keys.rend(); ++it) {
                const auto source = dictionary.ReadingAt(*it);
                dictionary.Tokens(*it, 1, [&](Token t) {
                    add(dictionary.Surface(t.index, source), source, reading.size());
                });
            }
        }
        for (auto& text : best) add(std::move(text), reading, reading.size());
        if (!prefixes.empty() && prefixes.back().second == reading.size()) {
            dictionary.Tokens(prefixes.back().first, 60, [&](Token t) {
                add(dictionary.Surface(t.index, reading), reading, reading.size());
            });
            prefixes.pop_back();
        }
    }
    add(reading, reading, reading.size());
    add(Katakana(reading), reading, reading.size());
    for (auto it = prefixes.rbegin(); it != prefixes.rend(); ++it) {
        const auto [key, length] = *it;
        const auto part = reading.substr(0, length);
        dictionary.Tokens(key, length == 1 ? 5 : 12, [&](Token t) {
            add(dictionary.Surface(t.index, part), part, length);
        });
    }
    return result;
}

void Learn(const Candidate& candidate) {
    if (candidate.reading.size() > 40 || candidate.text.size() + candidate.reading.size() > 500) return;
    const auto value = candidate.reading + L'\t' + candidate.text;
    RegSetKeyValueW(HKEY_CURRENT_USER, historyKey, HistorySlot(candidate.reading).c_str(),
        REG_SZ, value.c_str(), static_cast<DWORD>((value.size() + 1) * sizeof(wchar_t)));
}
}
