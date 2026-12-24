import Foundation

nonisolated struct HistoryStep: Sendable {
  private var asked: URLRequest?
  private var asksHistory = false
  private var item: URL?
  private var isStopped = false
  private(set) var isLost = false

  var redirect: URL? { isLost && item != nil && !isStopped && asked?.httpMethod == "GET" ? asked?.url : nil }

  mutating func allowed(_ request: URLRequest, isHistory: Bool) {
    asked = request
    asksHistory = isHistory
  }

  mutating func started() {
    ended()
    item = asksHistory ? asked?.url : nil
    asked = nil
  }

  mutating func ended() {
    item = nil
    isStopped = false
    isLost = false
  }

  mutating func returned(to url: URL) -> Bool {
    guard url == item, let asked, asked.url != url else { return false }
    isLost = true
    return true
  }

  mutating func reopened() {
    item = nil
  }

  mutating func stop() {
    isStopped = item != nil
  }
}
