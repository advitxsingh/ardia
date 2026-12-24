#if canImport(WebKit)
import WebKit

struct LoadStart {
  static let progressBeforeStart = 0.1

  private(set) var holdsStop = false
  private(set) var isAwaited = false
  private var isAsked = false
  private var isReplaced = false
  private var navigation: WKNavigation?

  mutating func requested(_ navigation: WKNavigation?) {
    self = LoadStart()
    self.navigation = navigation
    isAwaited = true
  }

  mutating func allowed() {
    if isAsked, holdsStop { isReplaced = true } else if isAsked { navigation = nil }
    isAwaited = true
    isAsked = true
  }

  mutating func holdStop(isLoading: Bool, progress: Double) -> Bool {
    holdsStop = isAwaited && isLoading && progress <= Self.progressBeforeStart
    if isReplaced { navigation = nil }
    isReplaced = false
    return holdsStop
  }

  mutating func startsStopped(_ navigation: WKNavigation?) -> Bool {
    let isOwn = self.navigation.map { $0 === navigation } ?? !isReplaced
    guard isOwn || isReplaced else { return false }
    defer { self = LoadStart() }
    return isOwn && holdsStop
  }
}
#endif
