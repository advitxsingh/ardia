#include <cstdio>
#include <cstdlib>

#include "ardia/linux/ac_linux_main_world_evaluation.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/ardia/ac_devtools_call_shared.h"
#include "components/performance_manager/public/graph/page_node.h"

namespace performance_manager::policies {
extern bool (*g_ardia_only_own_devtools)(const PageNode* page_node);
bool KeptByDevTools(const PageNode* page_node);
}

namespace {

using performance_manager::policies::g_ardia_only_own_devtools;
using performance_manager::policies::KeptByDevTools;

#define CHECK(condition)                                   \
  if (!(condition)) {                                      \
    std::printf("line %d: %s\n", __LINE__, #condition);    \
    std::exit(1);                                          \
  }

struct Person : content::DevToolsAgentHostClient {
  void DispatchProtocolMessage(content::DevToolsAgentHost*, base::span<const uint8_t>) override {}
  void AgentHostClosed(content::DevToolsAgentHost*) override {}
};

void Drain() {
  base::SingleThreadTaskRunner::GetCurrentDefault()->Drain();
}

void Reply(content::DevToolsAgentHost& host, content::DevToolsAgentHostClient* client, std::string text) {
  client->DispatchProtocolMessage(&host, base::as_byte_span(text));
  Drain();
}

struct Tab {
  content::DevToolsAgentHost host;
  content::WebContents contents;
  performance_manager::PageNode page{contents.weak.GetWeakPtr()};
  std::string answer = "none";

  Tab() { contents.host = &host; }
  ~Tab() {
    contents.data.reset();
    Drain();
  }
  void Call() {
    ardia::CallDevTools(&contents, "Runtime.evaluate", base::DictValue(), std::nullopt,
                        [this](std::optional<base::DictValue> result, std::optional<std::string> error) {
                          answer = error ? *error : "ok";
                        });
  }
  void Evaluate() {
    ardiacore::EvaluateInMainWorld(&contents, "post('result', '1')", [this](std::optional<std::string> json) {
      answer = json.value_or("null");
    });
  }
  content::DevToolsAgentHostClient* Own() { return ardia::DevToolsAgentClientFor(&contents); }
};

void NoHookKeepsTheTab() {
  Tab tab;
  Person person;
  tab.host.AttachClient(&person);
  CHECK(!g_ardia_only_own_devtools);
  CHECK(KeptByDevTools(&tab.page));
}

void OnlyOwnSessionsLetTheTabSleep() {
  Tab tab;
  Person person;
  tab.Call();
  CHECK(!KeptByDevTools(&tab.page));
  tab.host.AttachClient(&person);
  CHECK(KeptByDevTools(&tab.page));
  tab.host.DetachClient(&person);
  CHECK(!KeptByDevTools(&tab.page));
  Reply(tab.host, tab.Own(), R"({"id":1,"result":{}})");
  CHECK(tab.answer == "ok");
  CHECK(!tab.host.IsAttached());
  tab.host.AttachClient(&person);
  CHECK(KeptByDevTools(&tab.page));
}

void AnUnknownPageIsKept() {
  Tab tab;
  tab.Call();
  tab.contents.host = nullptr;
  CHECK(KeptByDevTools(&tab.page));
  performance_manager::PageNode gone;
  CHECK(KeptByDevTools(&gone));
}

void ADiscardAnswersAPendingCall() {
  Tab tab;
  tab.Call();
  tab.contents.Discard(true);
  Drain();
  CHECK(tab.host.IsAttached());
  CHECK(tab.answer == "none");
  tab.contents.Discard();
  CHECK(!tab.host.IsAttached());
  Drain();
  CHECK(tab.answer == "the tab went to sleep");
  tab.Call();
  CHECK(tab.host.IsAttached());
}

void LinuxEvaluationIsOneOfOurOwnCalls() {
  Tab tab;
  tab.Evaluate();
  CHECK(tab.host.sent.size() == 1);
  CHECK(tab.host.sent[0].find(R"("awaitPromise":true)") != std::string::npos);
  CHECK(tab.host.sent[0].find(R"("returnByValue":true)") != std::string::npos);
  CHECK(!KeptByDevTools(&tab.page));
  Reply(tab.host, tab.Own(), R"({"id":1,"result":{"result":{"value":"{\"a\":1}"}}})");
  CHECK(tab.answer == R"({"a":1})");
  tab.Evaluate();
  Reply(tab.host, tab.Own(), R"({"id":2,"result":{"result":{"value":"1"},"exceptionDetails":{}}})");
  CHECK(tab.answer == "null");
  tab.answer = "none";
  tab.Evaluate();
  Reply(tab.host, tab.Own(), R"({"id":3,"error":{"message":"no"}})");
  CHECK(tab.answer == "null");
  tab.answer = "none";
  tab.contents.destroying = true;
  tab.Evaluate();
  Drain();
  CHECK(tab.answer == "null");
}

}

int main() {
  NoHookKeepsTheTab();
  OnlyOwnSessionsLetTheTabSleep();
  AnUnknownPageIsKept();
  ADiscardAnswersAPendingCall();
  LinuxEvaluationIsOneOfOurOwnCalls();
  std::printf("ok\n");
}
