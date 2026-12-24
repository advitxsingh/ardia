#include <cstdio>
#include <cstdlib>
#include <optional>
#include <vector>

struct Color {
  int r = 0, g = 0, b = 0;
  float alpha = 1;
  int Red() const { return r; }
  int Green() const { return g; }
  int Blue() const { return b; }
  bool IsOpaque() const { return alpha >= 1; }
  bool operator==(const Color&) const = default;
};

enum class Property { kBackground, kText };
Property GetCSSPropertyBackgroundColor() { return Property::kBackground; }
Property GetCSSPropertyColor() { return Property::kText; }
enum class ForcedColors { kNone, kActive };
namespace mojom::blink { enum class ColorScheme { kLight, kDark }; }

struct ComputedStyle {
  Color background{0, 0, 0, 0}, text;
  bool image = false, forced = false, inherits_text = false;
  const ComputedStyle* base = nullptr;
  Color VisitedDependentColor(Property p) const { return p == Property::kText ? text : background; }
  bool HasBackgroundImage() const { return image; }
  bool HasBackground() const { return image || background.alpha > 0; }
  bool ColorSchemeForced() const { return forced; }
  bool ColorIsInherited() const { return inherits_text; }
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
  bool force_dark_mode_enabled_ = true, keeps_authored_colors_ = false, root_sets_text_color_ = false;
  std::optional<PageColors> rejected_colors_;
  ForcedColors forced_colors = ForcedColors::kNone;
  mojom::blink::ColorScheme remote_owner = mojom::blink::ColorScheme::kDark;
  int recalcs = 0;
};

enum class Text { kUnset, kOnBody, kOnRoot };
struct Look {
  Color html{0, 0, 0, 0}, body{0, 0, 0, 0};
  Text source = Text::kUnset;
  Color text{};
  bool image = false;
};
struct Page {
  Look adapted, kept;
};

struct Document {
  mutable StyleEngine engine;
  LayoutView view;
  DocumentLifecycle lifecycle;
  ComputedStyle root_style, body_style, body_base;
  Element root{&root_style}, body{&body_style};
  Page page;
  bool main_frame = true, has_body = true, printing = false, active = true, declares_dark = false, rendering_had_begun = true;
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
  bool RenderingHadBegunForLastStyleUpdate() const { return rendering_had_begun; }

  void Show(const Look& look) { page = {look, look}; }
  void UpdateStyle() {
    const bool force = engine.GetForceDarkModeEnabled();
    const Look& look = force ? page.adapted : page.kept;
    engine.root_sets_text_color_ = look.source == Text::kOnRoot;
    root_style.forced = force && !declares_dark;
    root_style.background = look.html;
    body_style.background = look.body;
    body_style.image = look.image;
    body_style.inherits_text = look.source != Text::kOnBody;
    body_style.text = look.source != Text::kUnset ? look.text : (force || declares_dark) ? Color{255, 255, 255} : Color{};
    view.style = root_style.HasBackground() ? root_style : has_body ? body_style : ComputedStyle{};
    view.style.forced = root_style.forced;
  }
};

struct PostStyleUpdateScope {
  explicit PostStyleUpdateScope(Document& document) : document_(document), rendering_had_begun_(document.rendering_had_begun) { current_ = this; }
  ~PostStyleUpdateScope() { current_ = nullptr; }
  static PostStyleUpdateScope* current_;
  static bool RenderingHadBegun(const Document& document);
  Document& document_;
  const bool rendering_had_begun_;
  bool kept_authored_colors_ = false;
  bool ApplyAuthoredColors();
};

PostStyleUpdateScope* PostStyleUpdateScope::current_ = nullptr;
@RENDERING@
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

bool Keeps(Document& document) {
  Update(document);
  return document.engine.keeps_authored_colors_;
}

bool KeepsFresh(const Page& page) {
  Document document;
  document.page = page;
  return Keeps(document);
}

int main() {
  const Color white{255, 255, 255}, dark{15, 15, 15}, half{15, 15, 15, .5f}, none{0, 0, 0, 0}, black{};
  const auto shows = [](const Look& look) { return KeepsFresh({look, look}); };

  Expect(shows({none, dark}), "a dark page with unset text keeps its colors");
  Expect(shows({dark, none}), "so does one that sets it on html");
  Expect(shows({none, dark, Text::kOnBody, white}), "a dark page with light text keeps its colors");
  Expect(!shows({none, white}), "a white page is adapted");
  Expect(!shows({{34, 34, 34}, white}), "a white body over dark html is adapted");
  Expect(shows({{34, 34, 34}, dark}), "a dark body over dark html keeps its colors");
  Expect(!shows({none, {51, 51, 51}, Text::kOnBody, black}), "dark gutters around black text are adapted");
  Expect(!shows({none, dark, Text::kOnRoot, black}), "black text set on html counts as set");
  Expect(!shows({}), "an unset canvas is adapted");
  Expect(!shows({none, none, Text::kOnBody, white, true}), "an image without a canvas color is adapted");
  Expect(!shows({none, half, Text::kOnBody, white}), "a see-through canvas is adapted");
  Expect(shows({none, dark, Text::kOnBody, white, true}), "an image over a dark canvas keeps its colors");

  {
    Document d;
    d.Show({none, white});
    Expect(!Keeps(d), "starts light");
    d.Show({none, dark});
    Expect(Keeps(d), "a switch to dark keeps the page's colors");
    Expect(Update(d) == 1, "a settled page isn't styled again");
    d.printing = true;
    d.engine.force_dark_mode_enabled_ = false;
    Expect(Update(d) == 1 && d.engine.keeps_authored_colors_, "printing decides nothing");
    d.printing = false;
    d.engine.force_dark_mode_enabled_ = true;
    Expect(Update(d) == 1 && d.engine.keeps_authored_colors_, "and the page is as it was afterwards");
    d.engine.forced_colors = ForcedColors::kActive;
    Expect(!Keeps(d), "forced colors behave as before");
    d.engine.forced_colors = ForcedColors::kNone;
    d.has_body = false;
    Expect(!Keeps(d), "a page without a body is adapted");
  }
  {
    Document d;
    d.Show({none, dark});
    d.declares_dark = true;
    Expect(Update(d) == 1, "a page with its own dark style costs nothing");
  }
  {
    Document d;
    d.page = {{none, {18, 18, 18}}, {none, white}};
    Expect(!Keeps(d) && d.engine.rejected_colors_, "a system-color canvas stays adapted");
    Expect(Update(d) == 1, "and isn't tried again while it stays the same");
    d.Show({none, {17, 17, 17}, Text::kOnBody, white});
    Expect(Keeps(d), "until the page really switches to dark");
    d.engine.force_dark_mode_enabled_ = false;
    Update(d);
    Expect(!d.engine.keeps_authored_colors_ && !d.engine.rejected_colors_, "turning the setting off forgets it all");
  }
  {
    Document d;
    d.body_base.background = white;
    d.body_style.base = &d.body_base;
    d.Show({none, dark, Text::kOnBody, white});
    Expect(!Keeps(d), "a fade in progress is judged by where it ends");
  }
  {
    Document d;
    d.lifecycle.state = DocumentLifecycle::kVisualUpdatePending;
    d.Show({none, dark});
    Expect(!Keeps(d), "dirty style decides nothing");
  }
  for (const bool requested : {false, true}) {
    Document d, other;
    d.engine.force_dark_mode_enabled_ = requested;
    d.rendering_had_begun = false;
    PostStyleUpdateScope scope(d);
    d.rendering_had_begun = true;
    Expect(PostStyleUpdateScope::RenderingHadBegun(d) == !requested, "every pass of the first rendered update starts no transitions");
    Expect(PostStyleUpdateScope::RenderingHadBegun(other), "another document answers for itself");
  }
  for (const bool local : {false, true}) {
    HTMLFrameOwnerElement owner{mojom::blink::ColorScheme::kLight};
    Document d;
    d.main_frame = false;
    d.owner = local ? &owner : nullptr;
    for (const auto scheme : {mojom::blink::ColorScheme::kLight, mojom::blink::ColorScheme::kDark, mojom::blink::ColorScheme::kLight}) {
      owner.scheme = scheme;
      d.engine.remote_owner = local ? mojom::blink::ColorScheme::kDark : scheme;
      Expect(Keeps(d) == (scheme == mojom::blink::ColorScheme::kLight), "an idle see-through frame follows its live owner");
    }
  }

  std::vector<Look> looks;
  for (const Color& html : {none, dark}) {
    for (const Color& body : {none, dark, white}) {
      looks.push_back({html, body});
      looks.push_back({html, body, Text::kOnBody, black});
      looks.push_back({html, body, Text::kOnBody, white});
      looks.push_back({html, body, Text::kOnRoot, black});
    }
  }
  struct Known {
    Page page;
    bool keeps;
    StyleEngine::PageColors colors;
  };
  std::vector<Known> pages;
  for (const Look& adapted : looks) {
    for (const Look& kept : looks) {
      const bool only_dark_when_left_alone = shows(kept) && !shows(adapted);
      if (only_dark_when_left_alone) continue;
      Document darkened;
      darkened.page = {adapted, kept};
      darkened.UpdateStyle();
      pages.push_back({darkened.page, KeepsFresh(darkened.page), ReadPageColors(darkened)});
    }
  }
  int histories = 0;
  for (const Known& before : pages) {
    Document settled;
    settled.page = before.page;
    Update(settled);
    for (const Known& now : pages) {
      Document d = settled;
      d.root.style = &d.root_style;
      d.body.style = &d.body_style;
      d.page = now.page;
      const bool keeps = Keeps(d);
      const bool same_colors_as_rejected = settled.engine.rejected_colors_ == now.colors;
      Expect(same_colors_as_rejected || keeps == now.keeps, "any history gives the same answer as a fresh load");
      Expect(Update(d) == 1, "the next update never changes the answer");
      ++histories;
    }
  }
  std::printf("%d histories\n", histories);
  if (failures) return 1;
  std::puts("authored colors scenarios passed");
}
