#ifndef ARDIA_DESKTOP_TESTS_CLOSING_TABS_FAKES_H_
#define ARDIA_DESKTOP_TESTS_CLOSING_TABS_FAKES_H_

#include <functional>
#include <utility>
#include <vector>

namespace ardia::desktop {
struct DesktopTabObserver;
}
namespace content {
class WebContents {
 public:
  ardia::desktop::DesktopTabObserver* observer = nullptr;
};
}
namespace ardia::desktop {
struct DesktopTabObserver {
  bool closing = false;
  bool closing_after_unload() const { return closing; }
  static DesktopTabObserver* FromWebContents(content::WebContents* contents) { return contents->observer; }
};
}

struct TabStripModel {
  std::vector<content::WebContents*> tabs;
  int count() const { return static_cast<int>(tabs.size()); }
  content::WebContents* GetWebContentsAt(int index) { return tabs[static_cast<size_t>(index)]; }
};
class BrowserWindowInterface {
 public:
  TabStripModel model;
  TabStripModel* GetTabStripModel() { return &model; }
};
struct GlobalBrowserCollection {
  std::vector<BrowserWindowInterface*> browsers;
  static GlobalBrowserCollection* GetInstance() {
    static GlobalBrowserCollection collection;
    return &collection;
  }
  template <class F> void ForEach(F visit) {
    for (BrowserWindowInterface* browser : browsers) {
      if (!visit(browser)) return;
    }
  }
};

struct OpenPages {
  ardia::desktop::DesktopTabObserver observer;
  content::WebContents web_app;
  content::WebContents page{&observer};
  BrowserWindowInterface web_app_window{{{&web_app}}};
  BrowserWindowInterface window{{{&page}}};
  explicit OpenPages(bool closing) : observer{closing} {
    GlobalBrowserCollection::GetInstance()->browsers = {&web_app_window, &window};
  }
  ~OpenPages() { GlobalBrowserCollection::GetInstance()->browsers.clear(); }
  void PageIsGone() { window.model.tabs.clear(); }
};

namespace base {
class OnceClosure {
 public:
  OnceClosure() = default;
  OnceClosure(std::function<void()> run) : run_(std::move(run)) {}
  void Run() && { std::exchange(run_, nullptr)(); }
  void Reset() { run_ = nullptr; }

 private:
  std::function<void()> run_;
};
template <class T> T* Unretained(T* object) { return object; }
}

#endif
