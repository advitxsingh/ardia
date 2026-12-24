import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct HistoryStepTests {
  @Test(arguments: [
    (true, "https://a.test/home", "https://b.test/", true),
    (false, "https://a.test/home", "https://b.test/", false),
    (true, "https://b.test/home", "https://b.test/", false),
    (true, "https://a.test/home", "https://a.test/once", false),
    (true, "https://a.test/home", "https://www.a.test:8443/", false),
    (true, "https://a.test/home", "https://a.test/item", false),
  ])
  func `only a history step within a site, back at its own address after a redirect to another, may be lost`(isHistory: Bool, page: String, target: String, waits: Bool) throws {
    let item = try #require(URL(string: "https://a.test/item"))
    let redirect = URLRequest(url: try #require(URL(string: target)))
    var step = HistoryStep()
    step.allowed(URLRequest(url: item), isHistory: isHistory)
    step.started(from: URL(string: page))
    let early = step.returned(to: item)
    #expect(!early)
    step.allowed(redirect, isHistory: isHistory)
    let returned = step.returned(to: item)
    #expect(returned == waits)
    #expect(step.redirect == (waits ? redirect : nil))

    var healthy = step
    healthy.pageAsked()
    #expect(!healthy.isWaiting && healthy.redirect == nil)

    var replaced = step
    replaced.ended()
    #expect(!replaced.isWaiting && replaced.redirect == nil)

    step.reopened()
    step.pageAsked()
    #expect(step.isWaiting == waits && step.redirect == nil)
    step.started(from: item)
    #expect(!step.isWaiting)
  }
}
