import ArdiaShell
import Foundation
import Testing
import WebKit
@testable import ArdiaRuntime
@testable import ArdiaWeb

@Suite("The core stores a page's title with that page's address", .serialized, .timeLimit(.minutes(2)))
struct PageTitleCommitTests {
  static func waitUntil(_ what: String, _ isTrue: () -> Bool) async throws {
    let deadline = Date.now.addingTimeInterval(30)
    while Date.now < deadline {
      if isTrue() { return }
      try await Task.sleep(for: .milliseconds(20))
    }
    Issue.record("timed out waiting for \(what)")
    throw CancellationError()
  }

  static func show(_ address: String, _ html: String, in view: WKWebView) throws {
    view.loadSimulatedRequest(URLRequest(url: try #require(URL(string: address))), responseHTML: html)
  }

  @Test("An untitled page never takes the last page's name, and a moved address keeps its own")
  func titlesStayWithTheirPages() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let model = AppModel(core: runtime)
    let session = ClearOnLeavingTests.session(in: nil)
    session.attach(model)
    let opened = try runtime.apply(.open(url: "https://start.example/", isPrivate: false, fromAnotherApp: false), nowMs: 1)
    let id = try #require(opened.selectedId)
    let tab = WebTab(id: id, isPrivate: false, url: nil, title: "", session: session)
    tab.makeLive()
    defer { withExtendedLifetime((model, session)) { tab.discard() } }
    let view = try #require(tab.webView)
    func stored() -> [String] { runtime.tabsSnapshot().tabs.filter { $0.id == id }.flatMap { [$0.url, $0.title] } }

    try Self.show("https://a.example/", "<title>Article</title><p>First", in: view)
    try await Self.waitUntil("the titled page") { stored() == ["https://a.example/", "Article"] }
    _ = try await view.evaluateJavaScript("history.pushState({}, '', '/moved'); 1")
    try await Self.waitUntil("the moved address") { stored() == ["https://a.example/moved", "Article"] }

    try Self.show("https://b.example/", "<p>Second", in: view)
    try await Self.waitUntil("the untitled page") { stored().first == "https://b.example/" && !view.isLoading }
    try await Task.sleep(for: .milliseconds(300))
    #expect(stored() == ["https://b.example/", ""])

    let library = LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none)
    let visits = try await library.history(query: "")
    #expect(visits.first { $0.url == "https://b.example/" }?.title.contains("Article") == false)
    await runtime.close()
  }
}
