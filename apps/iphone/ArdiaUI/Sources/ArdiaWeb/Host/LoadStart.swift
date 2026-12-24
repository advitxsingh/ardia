#if canImport(WebKit)
import WebKit

struct LoadStart {
  enum Wait { case none, requested, asked }

  static let progressBeforeStart = 0.1

  private(set) var holdsStop = false
  private(set) var wait = Wait.none
  private var navigation: WKNavigation?

  static func requested(_ navigation: WKNavigation?) -> LoadStart {
    LoadStart(wait: .requested, navigation: navigation)
  }

  mutating func asked() {
    if wait == .asked, navigation == nil || !holdsStop { self = LoadStart() }
    wait = .asked
  }

  mutating func holdStop(isLoading: Bool, progress: Double) -> Bool {
    holdsStop = wait != .none && isLoading && progress <= Self.progressBeforeStart
    if wait == .asked { navigation = nil }
    return holdsStop
  }

  mutating func startsStopped(_ started: WKNavigation?) -> Bool {
    let isOwn = navigation == nil || navigation === started
    guard isOwn || wait == .asked else { return false }
    defer { self = LoadStart() }
    return isOwn && holdsStop
  }
}
#endif
