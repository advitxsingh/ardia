import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const sources = fileURLToPath(new URL("../src", import.meta.url));
const host = readFileSync(join(sources, "ardia/win/host.cc"), "utf8");
const regionCode = host.slice(host.indexOf("\nint Scaled("), host.indexOf("\nbool IsArranged("));
const shapeCode = host.slice(host.search(/\n(void|bool) Shape\(HWND window,/), host.indexOf("\nstd::string Text("));
const constants = host.match(/^constexpr int kCombineError = .*$/m)?.[0] ?? "";

const GDI = `
#include <cmath>
#include <cstdio>
#include <optional>
#include <set>
#include <type_traits>
#include <vector>

#include "ardia/win/region_shape.h"

#define TRUE 1
using BOOL = int;
using DWORD = unsigned;
struct RECT { int left, top, right, bottom; };
struct RGNDATAHEADER { DWORD dwSize, iType, nCount, nRgnSize; RECT rcBound; };
struct RGNDATA { RGNDATAHEADER rdh; char Buffer[1]; };
constexpr DWORD RDH_RECTANGLES = 1;
constexpr int RGN_DIFF = 4;
struct FakeRegion { int cuts = 0; };
using HRGN = FakeRegion*;
struct FakeWindow { HRGN region = nullptr; };
using HWND = FakeWindow*;

std::set<HRGN> live;
int made_from_rows = 0, combined = 0;
int refused_from_rows = 0, refused_combine = 0;
bool refuse_set = false;

HRGN Make() { return *live.insert(new FakeRegion).first; }
HRGN CreateRectRgn(int, int, int, int) { return Make(); }
HRGN ExtCreateRegion(const void*, DWORD, const RGNDATA*) {
  return ++made_from_rows == refused_from_rows ? nullptr : Make();
}
int CombineRgn(HRGN into, HRGN from, HRGN cut, int) {
  if (!live.count(into) || !live.count(from) || !live.count(cut) || ++combined == refused_combine) {
    return 0;
  }
  ++into->cuts;
  return 3;
}
int SetWindowRgn(HWND window, HRGN region, BOOL) {
  if (region && (refuse_set || !live.erase(region))) {
    return 0;
  }
  delete window->region;
  window->region = region;
  return 1;
}
int DeleteObject(HRGN region) {
  if (!live.erase(region)) {
    return 0;
  }
  delete region;
  return 1;
}

namespace base {
struct Value;
using ListValue = std::vector<Value>;
struct Value {
  std::optional<double> number;
  ListValue list;
  std::optional<double> GetIfDouble() const { return number; }
  const ListValue* GetIfList() const { return number ? nullptr : &list; }
};
}
`;

const SCENARIOS = `
int failures = 0;

void Check(bool ok, const char* scenario, const char* what) {
  if (!ok) {
    std::fprintf(stderr, "%s: %s\\n", scenario, what);
    ++failures;
  }
}

base::Value Hole(double left) {
  base::Value hole;
  for (double number : {left, 10.0, 40.0, 40.0, 8.0}) {
    hole.list.push_back({number, {}});
  }
  return hole;
}

template <typename Window>
bool Show(Window window) {
  const base::ListValue holes{Hole(10), Hole(100)};
  const ardia_win::region_shape::Corners corners{12, 12, 12, 12};
  made_from_rows = combined = 0;
  if constexpr (std::is_void_v<decltype(ardia_win::Shape(window, 0, 0, 800, 600, corners, &holes, 1.0))>) {
    ardia_win::Shape(window, 0, 0, 800, 600, corners, &holes, 1.0);
    return true;
  } else {
    return ardia_win::Shape(window, 0, 0, 800, 600, corners, &holes, 1.0);
  }
}

void Refused(const char* scenario, void (*refuse)()) {
  refused_from_rows = refused_combine = 0;
  refuse_set = false;
  FakeWindow window;
  Check(Show(&window) && window.region && window.region->cuts == 2, scenario, "the page is cut before GDI refuses");
  refuse();
  bool ok = false;
  for (int placement = 0; placement < 1000; ++placement) {
    ok = Show(&window) || ok;
  }
  Check(!ok, scenario, "tab.show still answers ok");
  Check(live.empty(), scenario, "regions are never deleted and leak a GDI handle each");
  Check(!window.region, scenario, "the page keeps a stale, square or half-cut region instead of staying whole");
  for (HRGN region : live) {
    delete region;
  }
  live.clear();
  delete window.region;
}

void Uncut() {
  FakeWindow window;
  Show(&window);
  ardia_win::Shape(&window, 0, 0, 800, 600, {}, nullptr, 1.0);
  Check(!window.region && live.empty(), "nothing left to cut", "the page keeps its old cut");
}

int main() {
  Uncut();
  Refused("SetWindowRgn refused", [] { refuse_set = true; });
  Refused("CombineRgn returned ERROR", [] { refused_combine = 2; });
  Refused("GDI refused the page's rounded region", [] { refused_from_rows = 1; });
  Refused("GDI refused a rounded hole", [] { refused_from_rows = 3; });
  return failures ? 1 : 0;
}
`;

test("a page Windows refuses to cut stays whole, leaks no region and is reported", { skip: process.platform === "win32" }, () => {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-page-shape-"));
  try {
    const source = join(scratch, "shape.cc");
    const binary = join(scratch, "shape");
    writeFileSync(source, [GDI, "namespace ardia_win {", constants, regionCode, shapeCode, "}", SCENARIOS].join("\n"));
    execFileSync(process.env.CXX ?? "c++", ["-std=c++20", "-Wall", "-Wextra", "-Werror", "-I", sources, source, "-o", binary]);
    execFileSync(binary, { stdio: ["ignore", "pipe", "pipe"] });
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
