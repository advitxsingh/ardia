import Foundation

nonisolated struct HistoryStep: Sendable {
  private var asked: URLRequest?
  private var asksHistory = false
  private var item: URL?
  private(set) var isStopped = false
  private(set) var isWaiting = false

  var redirect: URLRequest? { isWaiting && item != nil ? asked : nil }

  mutating func pageAsked() {
    if item != nil { isWaiting = false }
  }

  mutating func allowed(_ request: URLRequest, isHistory: Bool) {
    asked = request
    asksHistory = isHistory
  }

  mutating func started(from page: URL?) {
    ended()
    if asksHistory, let page, Self.site(of: page) == asked?.url.flatMap(Self.site) { item = asked?.url }
    asked = nil
  }

  mutating func ended() {
    item = nil
    isStopped = false
    isWaiting = false
  }

  mutating func returned(to url: URL) -> Bool {
    guard url == item, let asked = asked?.url, Self.site(of: asked) != Self.site(of: url) else { return false }
    isWaiting = true
    return true
  }

  mutating func reopened() {
    item = nil
  }

  mutating func stop() {
    isStopped = item != nil
  }

  private static func site(of url: URL) -> String? {
    url.host().map { PageHost.registrable($0.lowercased()) }
  }
}
