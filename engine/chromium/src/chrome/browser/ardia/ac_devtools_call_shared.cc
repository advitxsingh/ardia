#include "chrome/browser/ardia/ac_devtools_call_shared.h"

#include <map>
#include <utility>

#include "ardia/core/ac_content_hooks.h"
#include "base/containers/span.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/task/single_thread_task_runner.h"
#include "components/performance_manager/public/graph/page_node.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/devtools_agent_host_client.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"

namespace performance_manager::policies {
extern bool (*g_ardia_only_own_devtools)(const PageNode* page_node);
}

namespace ardia {

namespace {

void Answer(DevToolsReply reply,
            std::optional<base::DictValue> result,
            std::optional<std::string> error) {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(std::move(reply), std::move(result), std::move(error)));
}

bool OnlyOwnDevToolsAttached(const performance_manager::PageNode* page) {
  base::WeakPtr<content::WebContents> contents = page->GetWebContents();
  if (!contents || !content::DevToolsAgentHost::HasFor(contents.get())) {
    return false;
  }
  scoped_refptr<content::DevToolsAgentHost> host =
      content::DevToolsAgentHost::GetOrCreateFor(contents.get());
  return host && host->IsAttached() &&
         !content::ArdiaHasOtherDevToolsClient(
             host.get(), {DevToolsAgentClientFor(contents.get())});
}

class DevToolsCaller : public content::DevToolsAgentHostClient,
                       public content::WebContentsObserver,
                       public content::WebContentsUserData<DevToolsCaller> {
 public:
  ~DevToolsCaller() override {
    if (host_) {
      host_->DetachClient(this);
    }
    FailAll("the tab is gone");
  }

  void Call(const std::string& method,
            base::DictValue params,
            std::optional<base::TimeDelta> timeout,
            DevToolsReply reply,
            DevToolsPreCall before_call) {
    if (before_call) {
      if (std::optional<std::string> error =
              before_call.Run(&GetWebContents(), method)) {
        Answer(std::move(reply), std::nullopt, std::move(error));
        return;
      }
    }
    if (!host_) {
      host_ = content::DevToolsAgentHost::GetOrCreateFor(&GetWebContents());
      if (!host_ || !host_->AttachClient(this)) {
        host_ = nullptr;
        Answer(std::move(reply), std::nullopt, "can't attach to the tab");
        return;
      }
    }
    const int id = next_id_++;
    base::DictValue message;
    message.Set("id", id);
    message.Set("method", method);
    message.Set("params", std::move(params));
    std::optional<std::string> json = base::WriteJson(message);
    if (!json) {
      Answer(std::move(reply), std::nullopt, "params aren't JSON");
      MaybeDetachSoon();
      return;
    }
    pending_[id] = std::move(reply);
    ++generation_;
    if (timeout) {
      base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
          FROM_HERE,
          base::BindOnce(&DevToolsCaller::TimedOut, weak_factory_.GetWeakPtr(), id),
          *timeout);
    }
    scoped_refptr<content::DevToolsAgentHost> host = host_;
    host->DispatchProtocolMessage(this, base::as_byte_span(*json));
  }

  void DispatchProtocolMessage(content::DevToolsAgentHost* agent_host,
                               base::span<const uint8_t> message) override {
    std::optional<base::DictValue> parsed = base::JSONReader::ReadDict(
        base::as_string_view(message), base::JSON_PARSE_CHROMIUM_EXTENSIONS);
    if (!parsed) {
      return;
    }
    std::optional<int> id = parsed->FindInt("id");
    if (!id) {
      return;
    }
    auto it = pending_.find(*id);
    if (it == pending_.end()) {
      return;
    }
    DevToolsReply reply = std::move(it->second);
    pending_.erase(it);
    MaybeDetachSoon();
    if (base::DictValue* error = parsed->FindDict("error")) {
      const std::string* text = error->FindString("message");
      Answer(std::move(reply), std::nullopt, text ? *text : "error");
      return;
    }
    base::DictValue* result = parsed->FindDict("result");
    Answer(std::move(reply), result ? std::move(*result) : base::DictValue(),
           std::nullopt);
  }

  void AgentHostClosed(content::DevToolsAgentHost* agent_host) override {
    host_ = nullptr;
    FailAll("the tab's DevTools target closed");
  }

  void WasDiscarded() override {
    if (!web_contents()->WasDiscarded()) {
      return;
    }
    if (scoped_refptr<content::DevToolsAgentHost> host = std::move(host_)) {
      host->DetachClient(this);
    }
    FailAll("the tab went to sleep");
  }

  bool MayAttachToURL(const GURL& url, bool is_webui) override { return true; }
  bool IsTrusted() override { return true; }
  bool MayReadLocalFiles() override { return false; }
  bool MayWriteLocalFiles() override { return false; }

 private:
  friend class content::WebContentsUserData<DevToolsCaller>;

  explicit DevToolsCaller(content::WebContents* contents)
      : content::WebContentsObserver(contents),
        content::WebContentsUserData<DevToolsCaller>(*contents) {
    performance_manager::policies::g_ardia_only_own_devtools =
        &OnlyOwnDevToolsAttached;
  }

  void TimedOut(int id) {
    auto it = pending_.find(id);
    if (it == pending_.end()) {
      return;
    }
    DevToolsReply reply = std::move(it->second);
    pending_.erase(it);
    Answer(std::move(reply), std::nullopt, "timed out");
    MaybeDetachSoon();
  }

  void MaybeDetachSoon() {
    if (!pending_.empty()) {
      return;
    }
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&DevToolsCaller::DetachIfIdle,
                                  weak_factory_.GetWeakPtr(), generation_));
  }

  void DetachIfIdle(int generation) {
    if (generation != generation_ || !pending_.empty() || !host_) {
      return;
    }
    scoped_refptr<content::DevToolsAgentHost> host = std::move(host_);
    host->DetachClient(this);
  }

  void FailAll(const std::string& why) {
    std::map<int, DevToolsReply> pending = std::move(pending_);
    pending_.clear();
    for (auto& [id, reply] : pending) {
      Answer(std::move(reply), std::nullopt, why);
    }
  }

  scoped_refptr<content::DevToolsAgentHost> host_;
  int next_id_ = 1;
  std::map<int, DevToolsReply> pending_;
  int generation_ = 0;
  base::WeakPtrFactory<DevToolsCaller> weak_factory_{this};
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(DevToolsCaller);

}

void CallDevTools(content::WebContents* contents,
                  const std::string& method,
                  base::DictValue params,
                  std::optional<base::TimeDelta> timeout,
                  DevToolsReply reply,
                  DevToolsPreCall before_call) {
  if (!contents) {
    Answer(std::move(reply), std::nullopt, "no tab");
    return;
  }
  DevToolsCaller::CreateForWebContents(contents);
  DevToolsCaller::FromWebContents(contents)->Call(
      method, std::move(params), timeout, std::move(reply), std::move(before_call));
}

content::DevToolsAgentHostClient* DevToolsAgentClientFor(
    content::WebContents* contents) {
  return contents ? DevToolsCaller::FromWebContents(contents) : nullptr;
}

}
