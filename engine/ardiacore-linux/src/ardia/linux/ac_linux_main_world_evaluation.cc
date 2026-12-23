#include "ardia/linux/ac_linux_main_world_evaluation.h"

#include <utility>

#include "ardia/linux/ac_linux_main_world_evaluation_script.h"
#include "base/functional/bind.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_devtools_call_shared.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore {

namespace {

namespace script = linux_app::main_world_evaluation;

std::optional<std::string> PostedJson(const base::DictValue& result) {
  if (result.FindDict("exceptionDetails")) {
    return std::nullopt;
  }
  const base::DictValue* value = result.FindDict("result");
  const std::string* json = value ? value->FindString("value") : nullptr;
  if (!json || !script::KeepsResult(json->size())) {
    return std::nullopt;
  }
  return *json;
}

}

void EvaluateInMainWorld(content::WebContents* contents,
                         const std::string& code,
                         MainWorldEvaluated done) {
  base::DictValue params;
  params.Set("expression", script::Expression(code));
  params.Set("awaitPromise", true);
  params.Set("returnByValue", true);
  ardia::CallDevTools(
      contents && !contents->IsBeingDestroyed() ? contents : nullptr,
      "Runtime.evaluate", std::move(params), std::nullopt,
      base::BindOnce(
          [](MainWorldEvaluated done, std::optional<base::DictValue> result,
             std::optional<std::string> error) {
            std::move(done).Run(result ? PostedJson(*result) : std::nullopt);
          },
          std::move(done)));
}

}
