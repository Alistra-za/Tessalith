// One after the other: the same result every run.
#pragma once
namespace tbb {
template <class I, class F>
void parallel_for_each(I from, I to, F&& f) { for (; from != to; ++from) f(*from); }

namespace this_task_arena {
template <class F>
void isolate(F&& f) { f(); }
}
}
