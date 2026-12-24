import Foundation
import Testing
import WebKit
@testable import ArdiaWeb

@Suite("Stop ends a load that a redirect moved to another site", .serialized, .timeLimit(.minutes(2)))
struct StoppedRedirectTests {
  static func waitUntil(_ what: String, seconds: Double = 30, _ isTrue: () -> Bool) async throws {
    let deadline = Date.now.addingTimeInterval(seconds)
    while Date.now < deadline {
      if isTrue() { return }
      try await Task.sleep(for: .milliseconds(1))
    }
    Issue.record("timed out waiting for \(what)")
    throw CancellationError()
  }

  @Test("The old page and address stay, and the stopped address opens when asked again", arguments: [0, 5, 100, 300])
  func stopDuringARedirect(delay: Int) async throws {
    let server = try await LocalPageServer()
    let session = ClearOnLeavingTests.session(in: nil)
    let tab = WebTab(id: "stopped", isPrivate: false, url: nil, title: "", session: session)
    tab.makeLive()
    defer {
      withExtendedLifetime(session) { tab.discard() }
      server.stop()
    }
    let home = try server.address("/untitled"), other = try server.address("/late", host: "localhost")
    server.redirects["/redirect"] = other
    tab.load(home)
    try await Self.waitUntil("the first page") { tab.lastCommittedURL == home && !tab.state.isLoading }

    tab.load(try server.address("/redirect"))
    try await Self.waitUntil("the redirect") { tab.webView?.url == other }
    try await Task.sleep(for: .milliseconds(delay))
    tab.stopLoading()
    try await Self.waitUntil("Stop to end the load", seconds: 5) { !tab.state.isLoading && tab.state.url == home }
    try await Task.sleep(for: .milliseconds(500))
    #expect(!tab.state.isLoading)
    #expect(tab.state.url == home)
    #expect(tab.lastCommittedURL == home)

    let loads = tab.state.loadGeneration
    server.pages["/late"] = "<title>Late</title>"
    tab.load(other)
    try await Self.waitUntil("the stopped address to open") { tab.lastCommittedURL == other && !tab.state.isLoading }
    #expect(tab.state.loadGeneration == loads + 1)
    #expect(tab.state.url == other)
  }
}
