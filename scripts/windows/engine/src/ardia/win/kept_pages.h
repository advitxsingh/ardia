#ifndef ARDIA_WIN_KEPT_PAGES_H_
#define ARDIA_WIN_KEPT_PAGES_H_

#include <vector>

#include "ardia/desktop/ac_desktop_sleep_core.h"

namespace performance_manager {
class PageNode;
}

namespace performance_manager::policies {
extern bool (*g_ardia_keeps_page)(const PageNode* page_node);
}

namespace ardia_win {

inline constexpr int kAnswersForm =
    ardia::desktop::kDesktopKeptByPostedDocument;
inline constexpr int kRunsDownload = ardia::desktop::kDesktopKeptByDownload;
inline constexpr int kOpensLivePage = ardia::desktop::kDesktopKeptByOpenedPage;
inline constexpr int kUnsavedAfterUse =
    ardia::desktop::kDesktopKeptByBeforeUnload;
inline constexpr int kHoldsWebLock = ardia::desktop::kDesktopKeptByWebLock;
inline constexpr int kHoldsBlockingIndexedDBLock =
    ardia::desktop::kDesktopKeptByIndexedDBLock;
inline constexpr int kLiveConnection = ardia::desktop::kDesktopKeptByLiveWebRTC;
inline constexpr int kInspectedByAnotherClient =
    ardia::desktop::kDesktopKeptByDevToolsClient;

std::vector<int> KeptBy(const performance_manager::PageNode* page);

void AskBeforeDiscards();

}

#endif
