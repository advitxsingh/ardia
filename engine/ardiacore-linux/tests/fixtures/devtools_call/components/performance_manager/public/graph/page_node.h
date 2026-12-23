#pragma once
#include "content/public/browser/web_contents.h"

namespace performance_manager {
struct PageNode {
  base::WeakPtr<content::WebContents> contents;
  base::WeakPtr<content::WebContents> GetWebContents() const { return contents; }
};
}
