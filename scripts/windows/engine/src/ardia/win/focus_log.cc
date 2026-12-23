#include "ardia/win/focus_log.h"

#include <stdint.h>

#include <string>

#include "base/strings/strcat.h"
#include "base/strings/string_number_conversions.h"
#include "base/time/time.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "components/javascript_dialogs/app_modal_dialog_controller.h"
#include "components/javascript_dialogs/app_modal_dialog_queue.h"
#include "components/javascript_dialogs/app_modal_dialog_view.h"
#include "content/public/browser/render_process_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/web_contents.h"
#include "ui/aura/client/focus_client.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/base/ime/input_method.h"
#include "ui/views/focus/focus_manager.h"
#include "ui/views/widget/widget.h"
#include "ui/wm/public/activation_client.h"

namespace ardia_win {

namespace {

HANDLE OpenLog() {
  std::wstring path(1024, L'\0');
  const DWORD length = ::GetEnvironmentVariableW(
      L"ARDIA_FOCUS_LOG", path.data(), static_cast<DWORD>(path.size()));
  if (!length || length >= path.size()) {
    return INVALID_HANDLE_VALUE;
  }
  path.resize(length);
  return ::CreateFileW(path.c_str(), FILE_APPEND_DATA,
                       FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_ALWAYS,
                       FILE_ATTRIBUTE_NORMAL, nullptr);
}

HANDLE Log() {
  static const HANDLE log = OpenLog();
  return log;
}

std::string Mark(const void* thing) {
  return thing ? base::NumberToString(static_cast<uint64_t>(
                     reinterpret_cast<uintptr_t>(thing) % 1000000))
               : "none";
}

std::string_view YesNo(bool value) {
  return value ? "yes" : "no";
}

bool QuestionShowing() {
  auto* queue = javascript_dialogs::AppModalDialogQueue::GetInstance();
  return queue->active_dialog() && queue->active_dialog()->view() &&
         queue->active_dialog()->view()->IsShowing();
}

std::string NameOf(const aura::Window* window,
                   TabStripModel* tabs,
                   content::WebContents* shown) {
  if (!window) {
    return "none";
  }
  for (int i = 0; tabs && i < tabs->count(); ++i) {
    content::WebContents* contents = tabs->GetWebContentsAt(i);
    content::RenderWidgetHostView* view = contents->GetRenderWidgetHostView();
    if (view && view->GetNativeView() == window) {
      return base::StrCat({contents == shown ? "shown" : "hidden", " tab ",
                           base::NumberToString(i)});
    }
  }
  return base::StrCat({"another window ", Mark(window)});
}

}

bool FocusLogOn() {
  return Log() != INVALID_HANDLE_VALUE;
}

void LogFocus(std::string_view when,
              HWND window,
              TabStripModel* tabs,
              content::WebContents* shown) {
  if (!FocusLogOn()) {
    return;
  }
  const HWND native = ::GetFocus();
  std::string line = base::StrCat(
      {base::NumberToString(
           (base::TimeTicks::Now() - base::TimeTicks()).InMilliseconds()),
       " ", when, " | question ", YesNo(QuestionShowing()), " | native focus ",
       !native            ? "none"
       : native == window ? "this page window"
                          : "elsewhere"});
  content::RenderWidgetHostView* view =
      shown ? shown->GetRenderWidgetHostView() : nullptr;
  aura::Window* page = view ? view->GetNativeView() : nullptr;
  aura::Window* root = page ? page->GetRootWindow() : nullptr;
  if (!root) {
    line += " | shown page without a root window";
  } else {
    aura::client::FocusClient* focus = aura::client::GetFocusClient(root);
    wm::ActivationClient* activation = wm::GetActivationClient(root);
    ui::InputMethod* typing = root->GetHost()->GetInputMethod();
    views::Widget* widget = views::Widget::GetTopLevelWidgetForNativeView(page);
    views::FocusManager* manager = widget ? widget->GetFocusManager() : nullptr;
    line += base::StrCat(
        {" | blocked ",
         YesNo(view->GetRenderWidgetHost()->GetProcess()->IsBlocked()),
         " | page view has focus ", YesNo(view->HasFocus()),
         " | focus client: ",
         focus ? NameOf(focus->GetFocusedWindow(), tabs, shown) : "missing",
         " | active window: ",
         activation ? Mark(activation->GetActiveWindow()) : "missing",
         " | input client ",
         typing ? YesNo(typing->GetTextInputClient() != nullptr) : "missing",
         " | views: focused ",
         manager ? Mark(manager->GetFocusedView()) : "missing", ", stored ",
         manager ? Mark(manager->GetStoredFocusView()) : "missing"});
  }
  line += "\r\n";
  DWORD written = 0;
  ::WriteFile(Log(), line.data(), static_cast<DWORD>(line.size()), &written,
              nullptr);
}

}
