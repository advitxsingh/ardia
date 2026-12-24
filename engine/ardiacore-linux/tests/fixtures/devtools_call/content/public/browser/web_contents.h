#pragma once
#include <algorithm>
#include <memory>
#include <string>
#include <vector>
#include "base/containers/span.h"
#include "base/functional/callback.h"

class GURL {};

namespace content {

class DevToolsAgentHost;
class WebContents;

class WebContentsObserver {
 public:
  explicit WebContentsObserver(WebContents* contents);
  virtual ~WebContentsObserver();
  virtual void WasDiscarded() {}
  WebContents* web_contents() const { return contents_; }

 private:
  WebContents* contents_;
};

struct UserData {
  virtual ~UserData() = default;
};

class WebContents {
 public:
  bool destroying = false;
  bool discarded = false;
  scoped_refptr<DevToolsAgentHost> host;
  std::vector<WebContentsObserver*> observers;
  std::unique_ptr<UserData> data;
  base::WeakPtrFactory<WebContents> weak{this};

  ~WebContents() { data.reset(); }
  bool IsBeingDestroyed() const { return destroying; }
  bool WasDiscarded() const { return discarded; }
  void Discard(bool navigation_about_to_commit = false) {
    discarded = !navigation_about_to_commit;
    for (WebContentsObserver* observer : std::vector(observers)) {
      observer->WasDiscarded();
    }
  }
};

inline WebContentsObserver::WebContentsObserver(WebContents* contents)
    : contents_(contents) {
  contents_->observers.push_back(this);
}
inline WebContentsObserver::~WebContentsObserver() {
  std::erase(contents_->observers, this);
}

template <typename T>
class WebContentsUserData : public UserData {
 public:
  explicit WebContentsUserData(WebContents& contents) : contents_(contents) {}
  WebContents& GetWebContents() { return contents_; }
  static void CreateForWebContents(WebContents* contents) {
    if (!contents->data) {
      contents->data.reset(new T(contents));
    }
  }
  static T* FromWebContents(WebContents* contents) {
    return static_cast<T*>(contents->data.get());
  }

 private:
  WebContents& contents_;
};

class DevToolsAgentHostClient {
 public:
  virtual ~DevToolsAgentHostClient() = default;
  virtual void DispatchProtocolMessage(DevToolsAgentHost*, base::span<const uint8_t>) = 0;
  virtual void AgentHostClosed(DevToolsAgentHost*) = 0;
  virtual bool MayAttachToURL(const GURL&, bool) { return true; }
  virtual bool IsTrusted() { return true; }
  virtual bool MayReadLocalFiles() { return true; }
  virtual bool MayWriteLocalFiles() { return true; }
};

struct DevToolsSession {
  DevToolsAgentHostClient* client;
  DevToolsAgentHostClient* GetClient() { return client; }
};

class DevToolsAgentHost {
 public:
  std::vector<std::unique_ptr<DevToolsSession>> attached;
  std::vector<std::string> sent;

  static bool HasFor(WebContents* contents) { return static_cast<bool>(contents->host); }
  static scoped_refptr<DevToolsAgentHost> GetOrCreateFor(WebContents* contents) {
    return contents->host;
  }
  std::vector<DevToolsSession*> sessions() const {
    std::vector<DevToolsSession*> all;
    for (const auto& session : attached) {
      all.push_back(session.get());
    }
    return all;
  }
  bool IsAttached() const { return !attached.empty(); }
  bool AttachClient(DevToolsAgentHostClient* client) {
    attached.push_back(std::make_unique<DevToolsSession>(client));
    return true;
  }
  bool DetachClient(DevToolsAgentHostClient* client) {
    return std::erase_if(attached, [&](auto& session) { return session->client == client; });
  }
  void DispatchProtocolMessage(DevToolsAgentHostClient*, base::span<const uint8_t> message) {
    sent.emplace_back(base::as_string_view(message));
  }
};

using DevToolsAgentHostImpl = DevToolsAgentHost;

}

#define WEB_CONTENTS_USER_DATA_KEY_DECL() static_assert(true)
#define WEB_CONTENTS_USER_DATA_KEY_IMPL(Type) static_assert(true)
