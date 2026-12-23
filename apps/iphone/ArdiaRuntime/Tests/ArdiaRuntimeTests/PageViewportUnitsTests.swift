import Testing
import UIKit
import WebKit
@testable import ArdiaWeb

@Suite("Pages measure svh and lvh from what's visible", .serialized, .timeLimit(.minutes(2)))
struct PageViewportUnitsTests {
  static let screen = CGRect(x: 0, y: 0, width: 402, height: 874)
  static let measure = """
    (() => {
      if (document.readyState !== 'complete' || !document.getElementById('small')) { return null }
      return ['small', 'large', 'dynamic'].map(id => document.getElementById(id).getBoundingClientRect().height)
    })()
    """
  static let page = """
    <!doctype html><meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
    <style>div { position: absolute; top: 0; width: 1px }</style>
    <div id="small" style="height:100svh"></div><div id="large" style="height:100lvh"></div><div id="dynamic" style="height:100dvh"></div>
    """

  static func liveTab() -> (WebSession, WebTab) {
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "viewport", isPrivate: true, url: nil, title: "", session: session)
    tab.makeLive()
    return (session, tab)
  }

  static func heights(in view: WKWebView, reaching wanted: [Double]) async throws -> [Double] {
    let deadline = Date.now.addingTimeInterval(8)
    var last: [Double] = []
    while Date.now < deadline {
      last = (try? await view.evaluateJavaScript(measure)) as? [Double] ?? last
      if last == wanted { break }
      try await Task.sleep(for: .milliseconds(50))
    }
    return last
  }

  @Test("A page as tall as the small or large viewport ends above the bar, whether it's open, folded or hidden")
  func unitsEndAtTheBar() async throws {
    let (session, tab) = Self.liveTab()
    defer { withExtendedLifetime(session) { tab.discard() } }
    let view = try #require(tab.webView)
    let controller = UIViewController()
    let window = try #require((UIWindow.self as NSObject.Type).init() as? UIWindow)
    window.frame = Self.screen
    window.rootViewController = controller
    controller.view.frame = Self.screen
    window.makeKeyAndVisible()
    let container = PageContainerView(frame: Self.screen)
    controller.view.addSubview(container)
    window.layoutIfNeeded()
    let top = container.safeAreaInsets.top
    try #require(top > 0)
    container.host(view, tab: tab)
    tab.setInsets(top: top, bottom: 88)
    let address = try #require(URL(string: "https://viewport.example/"))
    view.loadSimulatedRequest(URLRequest(url: address), responseHTML: Self.page)
    for bottom in [CGFloat(88), 56, 0] {
      tab.setInsets(top: top, bottom: bottom)
      let visible = Double(Self.screen.height - top - bottom)
      let heights = try await Self.heights(in: view, reaching: [visible, visible, visible])
      #expect(heights == [visible, visible, visible], "bar room \(bottom)")
      #expect(view.scrollView.contentOffset.y == -top)
    }
  }

  @Test(
    "Every layout takes the same room off the viewport units as off the page",
    arguments: [("portrait", 62, 88), ("landscape", 0, 71), ("iPhone Duo", 63, 0), ("Peek", 0, 0)])
  func everyLayout(name: String, top: Int, bottom: Int) throws {
    let (session, tab) = Self.liveTab()
    defer { withExtendedLifetime(session) { tab.discard() } }
    let view = try #require(tab.webView)
    view.frame = Self.screen
    tab.setInsets(top: CGFloat(top), bottom: CGFloat(bottom))
    let room = UIEdgeInsets(top: CGFloat(top), left: 0, bottom: CGFloat(bottom), right: 0)
    #expect(view.obscuredContentInsets == room)
    #expect(view.minimumViewportInset == room)
    #expect(view.maximumViewportInset == room)
  }

  @Test("In full screen nothing covers the page, and the room comes back afterwards")
  func fullscreen() async throws {
    let (session, tab) = Self.liveTab()
    defer { withExtendedLifetime(session) { tab.discard() } }
    let view = try #require(tab.webView)
    let container = PageContainerView(frame: Self.screen)
    container.host(view, tab: tab)
    tab.setInsets(top: 62, bottom: 88)
    let room = UIEdgeInsets(top: 62, left: 0, bottom: 88, right: 0)
    try #require(view.maximumViewportInset == room)
    tab.fullscreenChanged(true, in: view)
    #expect(view.minimumViewportInset == .zero)
    #expect(view.maximumViewportInset == .zero)
    tab.fullscreenChanged(false, in: view)
    let deadline = Date.now.addingTimeInterval(5)
    while view.maximumViewportInset != room, Date.now < deadline { try await Task.sleep(for: .milliseconds(10)) }
    #expect(view.minimumViewportInset == room)
    #expect(view.maximumViewportInset == room)
  }
}
