#pragma once

#include <windows.h>
#include <string>
#include <vector>

namespace yy {
struct Reading {
    std::wstring kana;
    std::wstring pending;
    std::wstring Text(bool flush = false) const;
};
struct Candidate {
    std::wstring text;
    std::wstring reading;
    size_t consumed;
};

Reading Romanize(std::wstring_view keys);
std::wstring Katakana(std::wstring text);
std::vector<Candidate> Convert(const std::wstring& reading, bool predict, bool learn);
void Learn(const Candidate& candidate);
bool OpenDictionary(HINSTANCE module);
}
