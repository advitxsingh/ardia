#ifndef ARDIA_WIN_FOCUS_LOG_H_
#define ARDIA_WIN_FOCUS_LOG_H_

#include <string_view>

#include <windows.h>

class TabStripModel;

namespace content {
class WebContents;
}

namespace ardia_win {

bool FocusLogOn();
void LogFocus(std::string_view when,
              HWND window,
              TabStripModel* tabs,
              content::WebContents* shown);

}

#endif
