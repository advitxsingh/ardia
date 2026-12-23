import ArdiaShell
import CryptoKit
import Foundation
import Testing
import WebKit
@testable import ArdiaRuntime
@testable import ArdiaWeb

@Suite("Filters that hide parts of a page", .serialized, .timeLimit(.minutes(2)))
struct HidingFilterTests {
  static let page = """
    <!doctype html><title>ready</title><p id="promo" class="promo">Promo</p><p id="side" class="side">Side</p><p id="text">Text</p>
    """

  static func isShown(_ id: String, in view: WKWebView) async throws -> Bool? {
    try await view.evaluateJavaScript("(() => { const e = document.getElementById('\(id)'); return e ? getComputedStyle(e).display !== 'none' : null })()") as? Bool
  }

  @Test("My Filters hides an element on its site and keeps exceptions")
  func myFiltersHide() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let text = "filters.example##.promo\nfilters.example##.side\nshop.filters.example#@#.side\n"
    let lists = [CoreFilterList(id: LiveContentRuleSource.myFiltersId, source: .filters(text: text))]
    let source = LiveContentRuleSource(runtime: runtime, bundledDirectory: nil, lists: { lists }, exemptHosts: { [] })
    let blocker = ContentBlocker(source: source)
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = .nonPersistent()
    blocker.prepare(configuration.userContentController, forHost: "filters.example", isPrivate: false)
    await blocker.refresh(isPrivate: false)

    let view = WKWebView(frame: CGRect(x: 0, y: 0, width: 320, height: 480), configuration: configuration)
    let visits = [
      ("https://www.filters.example/", false, false), ("https://shop.filters.example/", false, true), ("https://other.example/", true, true),
    ]
    for (address, showsPromo, showsSide) in visits {
      view.loadSimulatedRequest(URLRequest(url: try #require(URL(string: address))), responseHTML: Self.page)
      let deadline = Date.now.addingTimeInterval(15)
      while view.isLoading || view.url?.absoluteString != address, Date.now < deadline { try await Task.sleep(for: .milliseconds(20)) }
      while try await Self.isShown("text", in: view) != true, Date.now < deadline { try await Task.sleep(for: .milliseconds(20)) }
      #expect(try await Self.isShown("promo", in: view) == showsPromo, "\(address)")
      #expect(try await Self.isShown("side", in: view) == showsSide, "\(address)")
    }
    await runtime.close()
  }

  @Test("Every group of a big added list is small enough for the app to compile")
  func bigListsFit() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let long = String(repeating: "x", count: 300)
    let text = "||ads.example^\n" + (0..<40_000).map { "s\($0).example##.\(long)\($0)\n" }.joined()
    let rules = try #require(try await runtime.contentRules(bundledDir: nil, lists: [CoreFilterList(id: "big", source: .filters(text: text))]))
    #expect(rules.chunks().count == 3)
    for chunk in rules.chunks() {
      let json = try #require(rules.json(identifier: chunk.identifier))
      #expect(json.utf8.count <= ContentRuleListSpec.longestJSON)
    }
    await runtime.close()
  }

  @Test("Rules saved before hiding filters worked are built again after an update")
  func olderRulesAreBuiltAgain() {
    let older = SHA256.hash(data: Data("0.3.0\u{0}my-filters\u{0}fexample.com##.promo".utf8)).map { String(format: "%02x", $0) }.joined()
    let lists = [CoreFilterList(id: "my-filters", source: .filters(text: "example.com##.promo"))]
    #expect(ContentRulesCache.signature(bundledDir: nil, lists: lists, coreVersion: "0.3.0") != older)
  }
}
