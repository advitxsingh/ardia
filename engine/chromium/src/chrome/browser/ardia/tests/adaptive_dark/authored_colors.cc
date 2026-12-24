#include <cstdio>
#include <cstdlib>
#include <vector>

struct Color {
  int r = 0, g = 0, b = 0;
  float alpha = 1;
  static const Color kBlack;
  int Red() const { return r; }
  int Green() const { return g; }
  int Blue() const { return b; }
  bool IsOpaque() const { return alpha >= 1; }
  bool operator==(const Color&) const = default;
};
const Color Color::kBlack{};

enum class Property { kBackground, kText };
Property GetCSSPropertyBackgroundColor() { return Property::kBackground; }
Property GetCSSPropertyColor() { return Property::kText; }
enum class ForcedColors { kNone, kActive };
namespace mojom::blink { enum class ColorScheme { kLight, kDark }; }

struct ComputedStyle {
  Color background{0, 0, 0, 0}, text;
  bool image = false, forced = false;
  const ComputedStyle* base = nullptr;
  Color VisitedDependentColor(Property p) const { return p == Property::kText ? text : background; }
  bool HasBackgroundImage() const { return image; }
  bool HasBackground() const { return image || background.alpha > 0; }
  bool ColorSchemeForced() const { return forced; }
  const ComputedStyle* GetBaseComputedStyleOrThis() const { return base ? base : this; }
};
struct Element {
  const ComputedStyle* style = nullptr;
  const ComputedStyle* GetComputedStyle() const { return style; }
};
struct HTMLFrameOwnerElement {
  mojom::blink::ColorScheme scheme;
  mojom::blink::ColorScheme GetColorScheme() const { return scheme; }
};
struct LayoutView {
  ComputedStyle style;
  const ComputedStyle& Style() const { return style; }
};
struct DocumentLifecycle {
  enum LifecycleState { kVisualUpdatePending, kStyleClean, kLayoutClean };
  LifecycleState state = kStyleClean;
  LifecycleState GetState() const { return state; }
};

struct StyleEngine {
@ENGINE@
  ForcedColors GetForcedColors() const { return forced_colors; }
  mojom::blink::ColorScheme GetOwnerColorScheme() const { return remote_owner; }
  void PlatformColorsChanged() { ++recalcs; }
  bool force_dark_mode_enabled_ = true;
  AuthoredColors authored_colors_ = AuthoredColors::kAdapted;
  ForcedColors forced_colors = ForcedColors::kNone;
  mojom::blink::ColorScheme remote_owner = mojom::blink::ColorScheme::kDark;
  int recalcs = 0;
};

struct Look {
  Color background{0, 0, 0, 0};
  bool unset_text = true;
  Color text{};
  bool image = false;
};

struct Document {
  mutable StyleEngine engine;
  LayoutView view;
  DocumentLifecycle lifecycle;
  ComputedStyle root_style, body_style, body_base;
  Element root{&root_style}, body{&body_style};
  Look adapted, kept;
  bool main_frame = true, has_body = true, printing = false, active = true, declares_dark = false;
  const HTMLFrameOwnerElement* owner = nullptr;

  StyleEngine& GetStyleEngine() const { return engine; }
  const Element* documentElement() const { return &root; }
  const Element* FirstBodyElement() const { return has_body ? &body : nullptr; }
  const LayoutView* GetLayoutView() const { return &view; }
  const HTMLFrameOwnerElement* LocalOwner() const { return owner; }
  const DocumentLifecycle& Lifecycle() const { return lifecycle; }
  bool IsInMainFrame() const { return main_frame; }
  bool Printing() const { return printing; }
  bool IsActive() const { return active; }

  void Show(const Look& look) { adapted = kept = look; }
  void UpdateStyle() {
    const bool force = engine.GetForceDarkModeEnabled();
    const Look& look = force ? adapted : kept;
    root_style.forced = force && !declares_dark;
    body_style.background = look.background;
    body_style.image = look.image;
    body_style.text = !look.unset_text ? look.text : (force || declares_dark) ? Color{255, 255, 255} : Color{};
    view.style = has_body ? body_style : ComputedStyle{};
    view.style.forced = root_style.forced;
  }
};

struct PostStyleUpdateScope {
  explicit PostStyleUpdateScope(Document& document) : document_(document) {}
  Document& document_;
  bool kept_authored_colors_ = false;
  bool ApplyAuthoredColors();
};

@POLICY@
@APPLY@

int Update(Document& document) {
  PostStyleUpdateScope scope(document);
  int passes = 0;
  do {
    document.UpdateStyle();
    if (++passes > 4) {
      std::puts("FAILED: one update never settles");
      std::exit(1);
    }
  } while (scope.ApplyAuthoredColors());
  return passes;
}

int failures = 0;
void Expect(bool condition, const char* what) {
  if (!condition) {
    std::printf("FAILED: %s\n", what);
    ++failures;
  }
}

int main() {
  using Colors = StyleEngine::AuthoredColors;
  const Color white{255, 255, 255}, dark{15, 15, 15}, half{15, 15, 15, .5f}, none{0, 0, 0, 0};
  const auto keeps = [](Document& d) { Update(d); return d.engine.authored_colors_ == Colors::kKept; };
  const auto shows = [&](const Look& look) { Document d; d.Show(look); return keeps(d); };

  Expect(shows({dark}), "a dark page with unset text keeps its colors");
  Expect(shows({dark, false, white}), "a dark page with light text keeps its colors");
  Expect(!shows({white}), "a white page is adapted");
  Expect(!shows({{51, 51, 51}, false, {}}), "dark gutters around black text are adapted");
  Expect(!shows({none}), "an unset canvas is adapted");
  Expect(!shows({none, false, white, true}), "an image without a canvas color is adapted");
  Expect(!shows({half, false, white}), "a see-through canvas is adapted");
  Expect(shows({dark, false, white, true}), "an image over a dark canvas keeps its colors");

  {
    Document d;
    d.Show({white});
    Expect(!keeps(d), "starts light");
    d.Show({dark});
    Expect(keeps(d), "a switch to dark keeps the page's colors");
    Expect(Update(d) == 1, "a settled page isn't styled again");
    d.Show({white});
    Expect(!keeps(d), "a switch to light adapts again");
    d.Show({dark});
    Expect(keeps(d), "and back");
    d.printing = true;
    d.engine.force_dark_mode_enabled_ = false;
    Expect(Update(d) == 1 && d.engine.authored_colors_ == Colors::kKept, "printing decides nothing");
    d.printing = false;
    d.engine.force_dark_mode_enabled_ = true;
    Expect(Update(d) == 1 && d.engine.authored_colors_ == Colors::kKept, "and the page is as it was afterwards");
    d.engine.forced_colors = ForcedColors::kActive;
    Expect(!keeps(d), "forced colors behave as before");
    d.engine.forced_colors = ForcedColors::kNone;
    d.has_body = false;
    Expect(!keeps(d), "a page without a body is adapted");
  }
  {
    Document d;
    d.Show({dark});
    d.declares_dark = true;
    Expect(Update(d) == 1, "a page with its own dark style costs nothing");
  }
  {
    Document d;
    d.adapted = {{18, 18, 18}};
    d.kept = {white};
    Expect(!keeps(d) && d.engine.authored_colors_ == Colors::kUnstable, "a system-color canvas stays adapted");
    Expect(Update(d) == 1, "and is never tried again");
    d.engine.force_dark_mode_enabled_ = false;
    Update(d);
    Expect(d.engine.authored_colors_ == Colors::kAdapted, "turning the setting off forgets it");
  }
  {
    Document d;
    d.body_base.background = white;
    d.body_style.base = &d.body_base;
    d.Show({dark, false, white});
    Expect(!keeps(d), "a fade in progress is judged by where it ends");
  }
  {
    Document d;
    d.lifecycle.state = DocumentLifecycle::kVisualUpdatePending;
    d.Show({dark});
    Expect(!keeps(d), "dirty style decides nothing");
  }
  for (const bool local : {false, true}) {
    for (const auto scheme : {mojom::blink::ColorScheme::kLight, mojom::blink::ColorScheme::kDark}) {
      const HTMLFrameOwnerElement owner{scheme};
      Document d;
      d.main_frame = false;
      d.owner = local ? &owner : nullptr;
      d.engine.remote_owner = local ? mojom::blink::ColorScheme::kLight : scheme;
      Expect(keeps(d) == (scheme == mojom::blink::ColorScheme::kLight), "a see-through frame follows its live owner");
    }
  }

  std::vector<Look> looks;
  for (const Color& background : {none, half, dark, white, Color{120, 120, 120}}) {
    for (const bool image : {false, true}) {
      looks.push_back({background, true, {}, image});
      for (const Color& text : {Color{}, Color{34, 34, 34}, white}) looks.push_back({background, false, text, image});
    }
  }
  for (const bool main_frame : {true, false}) {
    for (const Look& a : looks) {
      for (const Look& b : looks) {
        for (const Look& before : looks) {
          Document d;
          d.main_frame = main_frame;
          d.Show(before);
          Update(d);
          d.adapted = a;
          d.kept = b;
          Update(d);
          const int recalcs = d.engine.recalcs;
          Update(d);
          Expect(d.engine.recalcs == recalcs, "the next update never changes the answer");
        }
      }
    }
  }
  if (failures) return 1;
  std::puts("authored colors scenarios passed");
}
