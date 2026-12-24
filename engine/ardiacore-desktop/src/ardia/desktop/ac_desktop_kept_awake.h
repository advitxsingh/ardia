#ifndef ARDIA_DESKTOP_AC_DESKTOP_KEPT_AWAKE_H_
#define ARDIA_DESKTOP_AC_DESKTOP_KEPT_AWAKE_H_

namespace content {
class WebContents;
}

namespace ardia::desktop {

bool PageAnswersForm(content::WebContents* contents);
bool PageRunsDownload(content::WebContents* contents);

}

#endif
