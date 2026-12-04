---
name: rust-1-100
description: Use when writing or reviewing Rust in this repo (MSRV 1.100, toolchain 1.100.1). Lists what Rust 1.96 to 1.100 added, deprecated or broke (new std APIs, never type, assert_matches, Cargo lints, Clippy lints, compatibility breaks) so you do not write the pre-1.96 forms from memory.
---

# Rust 1.96 to 1.100

(C) means verified locally with toolchain 1.100.1. Rust examples used edition 2021 unless noted. Compatibility rows marked *per release notes* rely on the upstream account for the change. Versions identify when the feature or change landed.

Sources include the [Rust 1.100.1 release notes](https://raw.githubusercontent.com/rust-lang/rust/1.100.1/RELEASES.md) and the [Clippy changelog](https://raw.githubusercontent.com/rust-lang/rust-clippy/master/CHANGELOG.md).

## Language

| Feature or change | Ver | Example or effect |
|---|---|---|
| `assert_matches!` and `debug_assert_matches!` (C) | 1.96 | `std::assert_matches!(r, Ok(_))` prints the value on failure. |
| Never type `!` and `Infallible` alias (C) | 1.100 | `fn f() -> Result<u8, !> { Ok(1) }` |
| `expr` metavariables in `cfg` (C) | 1.96 | `#[cfg($e)]` inside a macro arm that captures `$e:expr`. |
| `ManuallyDrop` constants in patterns (C) | 1.96 | `const ZERO: ManuallyDrop<u8> = ManuallyDrop::new(0);` then `matches!(ManuallyDrop::new(0), ZERO)`. |
| Attribute macro on an out-of-line module (C) | 1.99 | `#[identity::identity] mod foo;` |
| C-variadic function definitions and `core::ffi::VaList` (C) | 1.99 | `unsafe extern "C" fn f(x: i32, _: ...) -> i32 { x }` |
| `extern "custom"` (C) | 1.100 | `unsafe extern "custom" { fn shim(); }` |
| Naked C-variadic functions (C) | 1.99 | `#[unsafe(naked)] unsafe extern "C" fn f(_: i32, _: ...) { core::arch::naked_asm!("ret"); }` on x86-64. |
| 128-bit integers in x86 `asm!` vector registers (C) | 1.99 | `unsafe { core::arch::asm!("/* {0} */", in(xmm_reg) n); }` with `n: u128`. |
| Trailing `self` in imports (C) | 1.97 | `use std::fmt::self;` |

## std / core APIs

| Feature or change | Ver | Example or effect |
|---|---|---|
| `Option::map_or_default`, `Result::map_or_default` (C) | 1.98 | `o.map_or_default(\|x\| x + 1)` |
| `bool::ok_or`, `bool::ok_or_else` (C) | 1.98 | `ok.ok_or("bad")` and `ok.ok_or_else(\|\| "bad")`. |
| `bool::toggle` (C) | 1.100 | `flag.toggle()` |
| `str` and `[T]` trimming, `Path::trim_prefix` (C) | 1.100 | `"ab.png".trim_suffix(".png").trim_prefix("a")`, `[1, 2, 3].trim_prefix(&[1]).trim_suffix(&[3])`, `Path::new("a/b/c").trim_prefix("a")`. |
| `str::strip_circumfix`, `[T]::strip_circumfix` (C) | 1.98 | `"[x]".strip_circumfix("[", "]")` and `v.strip_circumfix(&[1], &[3])`. |
| `str::substr_range`, `[T]::subslice_range` (C) | 1.98 | `v.subslice_range(&v[1..3])` returns `Some(core::range::Range { start: 1, end: 3 })`. |
| `Path::is_empty`, `PathBuf::into_string` (C) | 1.98 | `p.is_empty()` and `std::path::PathBuf::from("x").into_string().unwrap()`. |
| Integer and `NonZero` bit methods (C) | 1.97 | `isolate_highest_one`, `isolate_lowest_one`, `highest_one`, `lowest_one`. `bit_width` is for unsigned types. With `x: u32`, use `x.bit_width()`. |
| Integer `format_into` and `core::fmt::NumBuffer` (C) | 1.98 | `let mut buf = core::fmt::NumBuffer::new();` then `n.format_into(&mut buf)`. |
| `f32` and `f64` algebraic ops (C) | 1.98 | `a.algebraic_add(b)`, plus `algebraic_sub`, `algebraic_mul`, `algebraic_div` and `algebraic_rem`. Reassociation can change results. Keep ordinary operations where encoder bytes are pinned. |
| `NonZero::from_str_radix` (C) | 1.98 | `std::num::NonZeroU32::from_str_radix("ff", 16)` |
| `String::from_utf16le`, `from_utf16be` and `_lossy` variants (C) | 1.98 | `String::from_utf16be(&[0, 120])` |
| `String::from_utf8_lossy_owned`, `FromUtf8Error::into_utf8_lossy` (C) | 1.99 | `String::from_utf8_lossy_owned(vec![255])` and `String::from_utf8(vec![255]).unwrap_err().into_utf8_lossy()`. |
| `std::fs::set_times`, `set_times_nofollow` (C) | 1.99 | `std::fs::set_times_nofollow("file", std::fs::FileTimes::new())` |
| `LocalKey<Cell<T>>::update` (C) | 1.99 | `COUNT.update(\|n\| n + 1)` |
| `Vec::from_fn`, `Vec::into_parts` and `Vec::from_parts` (C) | 1.100 / 1.99 | `Vec::from_fn(3, \|i\| i as u8)` and `let (p, len, cap) = vec![1_u8].into_parts(); let v = unsafe { Vec::from_parts(p, len, cap) };` |
| `VecDeque::retain_back(&mut self, len: usize)` (C) | 1.99 | `q.retain_back(2)` keeps the last two elements of `q`, or all elements if it is shorter. |
| `IntoIterator` for `Box<[T; N]>` (C) | 1.99 | `IntoIterator::into_iter(Box::new([String::from("x")]))` |
| `Box::take`, `Box::map`, `Rc::map`, `Arc::map` (C) | 1.100 | `Box::take(Box::new(1_u8))`, `Box::map(Box::new(1_u8), u16::from)`, `Rc::map(Rc::new(1_u8), \|x\| u16::from(*x))` and the same closure with `Arc::map`. |
| `PartialEq<Cow<'_, [U]>>` for `Vec<T>`, `&[T]` and `&mut [T]` (C) | 1.100 | `vec![1] == c` or `&[1][..] == c` for `c: Cow<'_, [u8]>`. |
| Custom allocators via `std::alloc::Allocator` (C) | 1.100 | `Box::new_in(1, a)` for `a: A` where `A: Allocator`, and `let _: Vec<u8, Global> = Vec::new_in(Global);`. |
| `UnsafeCell::replace`, `as_ref_unchecked`, `as_mut_unchecked` (C) | 1.100 | `unsafe { cell.replace(2) }` returns the previous value. |
| `core::mem::DropGuard`, `core::mem::conjure_zst` (C) | 1.100 | `core::mem::DropGuard::new(1_u8, \|value\| assert_eq!(value, 1))` or `let _: () = unsafe { core::mem::conjure_zst() };`. |
| `Default` for `std::sync::Once` (C) | 1.100 | `std::sync::Once::default()` |
| `From<T>` for `LazyCell`, `LazyLock` and `AssertUnwindSafe` (C) | 1.96 | `let _: std::cell::LazyCell<u8> = 1_u8.into();` |
| `core::range::{Range, RangeFrom, RangeToInclusive}` and `std::range::legacy` (C) | 1.96 / 1.98 | `core::range::Range::from(1..3)` converts the edition 2021 range literal. |
| Iterating `NonZero` ranges (C) | 1.96 | `for i in a..b { assert!(i.get() < 3); }` with `a, b: NonZeroU8`. |
| `Default` for `RepeatN`, `FusedIterator` for `StepBy` (C) | 1.97 / 1.99 | `let _: core::iter::RepeatN<u8> = Default::default();` and `fused((0..10).step_by(2))` with a `FusedIterator` parameter. |
| `core::derive` and `std::derive` attribute paths (C) | 1.96 | `#[core::derive(Debug)] #[std::derive(Clone)] struct T;` |
| Windows `CommandExt::show_window`, `ChildExt::main_thread_handle` (C) | 1.100 | `std::process::Command::new("cmd").show_window(0)` with `CommandExt` in scope. `c.main_thread_handle()` with `ChildExt` in scope. |
| `Box::as_ptr`, `Box::as_mut_ptr` (C) | 1.98 | `Box::as_ptr(&b)` and `Box::as_mut_ptr(&mut b)`. |
| `Box::into_non_null`, `Box::from_non_null` (C) | 1.99 | `let ptr = Box::into_non_null(Box::new(1)); let _ = unsafe { Box::from_non_null(ptr) };` |
| `size_of_val_raw`, `align_of_val_raw`, `Layout::for_value_raw` (C) | 1.99 | `unsafe { core::alloc::Layout::for_value_raw(p) }` with `p: *const [u8]`. |
| `AtomicU32::from_mut`, `get_mut_slice`, `from_mut_slice` (C) | 1.98 | `core::sync::atomic::AtomicU32::from_mut_slice(&mut [1])`. Availability depends on the target's atomic alignment. |

## Const

| Feature or change | Ver | Example or effect |
|---|---|---|
| `char::is_control` in const contexts (C) | 1.97 | `const C: bool = '\n'.is_control();` |

## Cargo / rustdoc

| Feature or change | Ver | Example or effect |
|---|---|---|
| `[lints.cargo]` and `unused_dependencies` (C) | 1.100 | `[lints.cargo]` with `unused_dependencies = "warn"`. |
| Minimum registry publish age (C) | 1.100 | `registry.global-min-publish-age = "7 days"`. With `resolver.incompatible-publish-age = "deny"`, the resolver skips newer versions with publish times unless already locked. |
| `cargo install` uses an included `Cargo.lock` (C) | 1.100 | `--locked` warns if there is no lockfile. Dependency resolution otherwise follows the same rules as the default install. |
| Intermediate build directory layout (C) | 1.100 | Use `cargo build --message-format=json` and read `compiler-artifact.filenames`. |
| Built-in `debug` profile (C) | 1.99 | `cargo check --profile debug` |
| Edition 2024 workspace dependency override (C) | 1.99 | `dep = { workspace = true, default-features = false }` in a member manifest. |
| `build.warnings` config (C) | 1.97 | `[build]` with `warnings = "deny"`. |
| `resolver.lockfile-path` config (C) | 1.97 | `[resolver]` with `lockfile-path = "fallback-lock/Cargo.lock"`. |
| `-m` and guarded `cargo clean --target-dir` (C) | 1.97 | `-m` abbreviates `--manifest-path`. Cleaning a non-target directory fails if its `CACHEDIR.TAG` is missing or invalid. |
| `target.'cfg(...)'.rustdocflags` (C) | 1.96 | `[target.'cfg(windows)']` with `rustdocflags = ["--cfg=from_cargo"]`. |
| Git and alternate registry on a dependency (C) | 1.96 | `dummy = { git = "https://example.invalid/dummy", registry = "audit-probe" }`. Cargo uses the Git source locally and the registry for publication. |
| `rustdoc --emit`, `--remap-path-prefix` (C) | 1.97 | `--emit=dep-info` and `--remap-path-prefix FROM=TO`. |
| `rustdoc::unused_footnote_definition` (C) | 1.99 | Warns by default. Reference or remove an unused footnote. |
| `rustdoc::invalid_markdown_table` (C) | 1.100 | Warns by default. Escape a literal pipe inside a table cell with a backslash. |

## Clippy and rustc lints

| Lint | Ver | Default | Trigger or fix |
|---|---|---|---|
| `manual_pop_if` (C) | 1.96 | warn | For a conditional `Vec::pop`, use `v.pop_if(\|x\| *x > 5)`. |
| `manual_option_zip` (C) | 1.96 | warn | Use `a.zip(b)` for `a.and_then(\|x\| b.map(\|y\| (x, y)))`. |
| `manual_clear` (C) | 1.97 | warn | Replace `v.truncate(0)` with `v.clear()`. |
| `useless_borrows_in_formatting` (C) | 1.97 | warn | Use `format!("{}", x)` in place of `format!("{}", &x)` when the borrow is redundant. |
| `manual_slice_fill` on arrays (C) | 1.98 | warn | Replace the element-by-element assignment loop over `&mut a` with `a.fill(1)`. |
| `chunks_exact_to_as_chunks` (C) | 1.98 | warn | Use `v.as_chunks::<2>().0.iter()` to iterate the full array chunks. |
| `manual_isolate_lowest_one` (C) | 1.98 | warn | Use `x.isolate_lowest_one()`. |
| `for_unbounded_range` (C) | 1.98 | warn | Bound the range. For all `u8` values, use `0_u8..=u8::MAX`. |
| `by_ref_peekable_peek` (C) | 1.98 | warn | Keep a `Peekable` for non-consuming peeks. Use `next().as_ref()` when advancing is intended. |
| `unnecessary_unwrap_unchecked` (C) | 1.98 | warn | With a valid UTF-8 safety guarantee, use `std::str::from_utf8_unchecked(bytes)` for `from_utf8(bytes).unwrap_unchecked()`. |
| `mismatched_bit_width_type` (C) | 1.99 | warn | Check the integer type in `u64::BITS - x.leading_zeros()`. Use `x.bit_width()` if `x`'s width is intended. |
| `manual_bit_width` (C) | 1.99 | allow | Use `x.bit_width()` for `u32::BITS - x.leading_zeros()` with a `u32`. |
| `block_scrutinee` (C) | 1.99 | warn | In editions before 2024, remove braces to keep temporaries through the expression or use a local binding to drop temporaries early. |
| `nonnull_unchecked_on_box_ptr` (C) | 1.99 | warn | Use `Box::into_non_null(b)` for `NonNull::new_unchecked(Box::into_raw(b))`. |
| `option_zip_none` (C) | 1.100 | warn | Use `None` for the existing result. Use `a.map(\|n\| (n, None))` if the tuple should keep the original value. |
| `needless_nonzero_get` (C) | 1.100 | warn | Call `x.ilog2()`, `x.leading_zeros()` or `x.trailing_zeros()` without `.get()`. |
| `suboptimal_flops` extension (C) | 1.100 | allow | Suggests `x.mul_add(y, z)` for `x * y + z` in const contexts. |
| `imprecise_flops` extension (C) | 1.100 | allow | Suggests `x.hypot(y)` for `x.mul_add(x, y * y).sqrt()`. |
| `explicit_counter_loop` suggestion (C) | 1.96 | warn | An unused loop index over `0..n` can become `for i in (3..).take(n)`. |
| `manual_div_ceil` fix handling (C) | 1.99 | warn | Use `x.div_ceil(8)` for `(x + 7) / 8`. Clippy skips a fix that changes how often a side-effectful divisor is evaluated. |
| `nonminimal_bool`, `overly_complex_bool_expr` moved to pedantic (C) | 1.97 | allow | Simplify `!(a > 3)` to `a <= 3` and `x \|\| (x && y)` to `x` in the respective probes. |
| `raw_borrows_via_references` (C) | 1.99 | allow | Use `&raw const x` in place of `&x as *const u8`. |
| `aligned_fields_in_packed` (C) | 1.100 | deny | Rework the layout when a `repr(C, packed)` type transitively contains a `repr(C, align(...))` type. |
| `c_void_returns` (C) | 1.98 | warn | Omit the return type for a C function that returns `void`. |
| `invalid_runtime_symbol_definitions` (C) | 1.98 | deny | Match the runtime symbol's expected signature or remove the attribute assigning that symbol name. |

## Compatibility

| Feature or change | Ver | Example or effect |
|---|---|---|
| Legacy integer constants such as `std::u32::MAX` are deprecated (C) | 1.99 | Use `u32::MAX`. `std::f32::consts::PI` remains valid. |
| Legacy `std::char` constants and functions have a planned deprecation (C) | 1.97 | Use `char::MAX`, `char::from_u32` and `char::from_digit`. The legacy forms still pass `-D warnings` on 1.100.1. |
| `Iterator::min`, `max`, `min_by_key` and `max_by_key` changed which `Ord` methods they use (C) | 1.100 | Keep `Ord` methods consistent with one another. |
| Never-type fallback is `!` in all editions (C) | 1.100 | When unit is intended, write `\|\| -> () { panic!() }`. |
| Closures capture `if let` pattern fields more precisely (C) | 1.100 | A moved field can be captured separately from a field borrowed by the same pattern. |
| `Infallible` aliases `!` and `box` patterns are removed (C) | 1.100 | Use ordinary binding and dereferencing in place of a `box` pattern. |
| `pin!(x)` no longer deref-coerces its argument (C) | 1.97 | For `x: &mut T`, it gives `Pin<&mut &mut T>`. Use `Pin::new(x)` for `Pin<&mut T>` when `T: Unpin`. |
| Inference relying on `f32: From<{float}>` warns (C) | 1.97 | Use `f32::from(1.0_f32)`. |
| Fast path when deriving `PartialOrd` and `Ord` together (C) | 1.98 | Keep field types' `PartialOrd` and `Ord` implementations consistent. |
| `BTreeMap::append` can panic with an inconsistent `Ord` (C) | 1.96 | Keep the key's ordering implementation consistent. |
| `assert_eq!` and `assert_ne!` introduce a temporary scope (C) | 1.98 | Operand temporaries can drop before later parts of the surrounding expression. |
| `repr(transparent)` has stricter rules for trivial fields (C) | 1.98 | Zero-sized `repr(C)` fields can count as non-trivial. |
| Generic `transmute` size checks account for representation attributes (C) | 1.98 | A generic pointer wrapper with increased alignment can fail the size check. |
| Generic `no_mangle` is a hard error. References to extern statics are ineligible for promotion (C) | 1.99 | Keep generic items mangled. Check the lifetimes of references to extern statics. |
| An exhausted legacy `RangeInclusive` can have different endpoints and slice-indexing behavior *(per release notes)* | 1.99 | Treat the endpoints after exhaustion as unspecified. |
| v0 is the default symbol mangling. Linker output warns by default (C) | 1.97 | Use a demangler that supports v0 for backtraces and profiler symbols. |
| Windows thread-local destructors use Fiber Local Storage *(per release notes)* | 1.98 | Windows implementation detail. |
| Windows TCP writes after local write shutdown return `ErrorKind::BrokenPipe` (C) | 1.97 | Handle `BrokenPipe` when writing after `shutdown(Shutdown::Write)`. |
| Some `Box` trait impls now accept arbitrary allocators *(per release notes)* | 1.100 | This can affect inference. Give the box an explicit type if the allocator is ambiguous. |
| `str::escape_debug` always escapes grapheme extenders (C) | 1.100 | `"a\u{301}".escape_debug()` escapes the combining accent after `a`. |
| Char and string `Debug` escape default-ignorable code points (C) | 1.98 | The `Debug` output for U+3164 contains `\u{3164}`. |
| The standard library uses Unicode 18.0.0 (C) | 1.100 | `char::UNICODE_VERSION == (18, 0, 0)` |
| Restored `Iterator` inference with associated-type bounds (C) | 1.100.1 | Affected patterns include overriding `nth` with an iterator bound on `<Self as Deref>::Target`. |
| Fixed x86-64 SysV FFI `bool` returns (C) | 1.99.1 | A false return once leaked higher bits of the return register. |
