// What the plugin's collision files take from the game and from Windows, included before each of them.
#pragma once
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include "tbb/tbb.h"

#include <atomic>
#include <cctype>
#include <functional>
#include <memory>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

namespace RE {
// The game's strings ignore case.
class BSFixedString {
	std::string low;

public:
	BSFixedString() = default;
	BSFixedString(const char* s) : low(s) {
		for (char& c : low) c = static_cast<char>(std::tolower(static_cast<unsigned char>(c)));
	}
	const char* c_str() const { return low.c_str(); }
	bool operator==(const BSFixedString& r) const { return low == r.low; }
};

struct BSIntrusiveRefCounted {
	unsigned references = 0;
};

template <class T>
class BSTSmartPointer {
	T* p = nullptr;

	void drop() {
		if (p && --p->references == 0) delete p;
		p = nullptr;
	}

public:
	BSTSmartPointer() = default;
	explicit BSTSmartPointer(T* o) : p(o) { if (p) ++p->references; }
	BSTSmartPointer(const BSTSmartPointer& o) : BSTSmartPointer(o.get()) {}
	template <class U>
	BSTSmartPointer(const BSTSmartPointer<U>& o) : BSTSmartPointer(o.get()) {}
	~BSTSmartPointer() { drop(); }
	BSTSmartPointer& operator=(const BSTSmartPointer& o) {
		T* was = std::exchange(p, o.p);
		if (p) ++p->references;
		if (was && --was->references == 0) delete was;
		return *this;
	}
	T* get() const { return p; }
	T* operator->() const { return p; }
	explicit operator bool() const { return p != nullptr; }
};

template <class T, class... A>
BSTSmartPointer<T> make_smart(A&&... a) { return BSTSmartPointer<T>(new T(std::forward<A>(a)...)); }
}

template <>
struct std::hash<RE::BSFixedString> {
	size_t operator()(const RE::BSFixedString& s) const { return std::hash<std::string>()(s.c_str()); }
};

namespace hdt {
template <class T>
RE::BSTSmartPointer<T> make_smart(T* p) { return RE::BSTSmartPointer<T>(p); }
}
