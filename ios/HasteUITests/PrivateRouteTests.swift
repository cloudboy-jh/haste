import Network
import XCTest

final class PrivateRouteTests: XCTestCase {
    func testTailnetAddressesUseNumericEndpointsAndAllowTheMacsActualPort() throws {
        let v4 = try XCTUnwrap(IPv4Address("100.64.0.1"))
        let v6 = try XCTUnwrap(IPv6Address("fd7a:115c:a1e0::1"))
        XCTAssertEqual(PrivateRoute(" 100.64.0.1\n")?.endpoint, .hostPort(host: .ipv4(v4), port: 48978))
        XCTAssertEqual(PrivateRoute("100.64.0.1:48979")?.endpoint, .hostPort(host: .ipv4(v4), port: 48979))
        XCTAssertEqual(PrivateRoute("FD7A:115C:A1E0::1")?.endpoint, .hostPort(host: .ipv6(v6), port: 48978))
        XCTAssertEqual(PrivateRoute("[fd7a:115c:a1e0::1]:65535")?.endpoint, .hostPort(host: .ipv6(v6), port: 65535))
        XCTAssertNotNil(PrivateRoute("100.127.255.254"))
    }

    func testNoPublicLocalMappedOrNameBasedRoute() {
        for input in ["", "8.8.8.8", "192.168.1.2", "127.0.0.1", "169.254.1.2", "100.63.255.255", "100.128.0.0",
                      "::1", "::ffff:100.64.0.1", "fe80::1", "fd7a:115c:a1df::1", "fd7a:115c:a1e1::1",
                      "[2606:4700:4700::1111]:48978", "mac.local", "100.64.0.1.example.org", "mac.ts.net"] {
            XCTAssertNil(PrivateRoute(input), input)
        }
    }

    func testAmbiguousAddressesAndMalformedPortsDoNotFallBackToTheDefaultPort() {
        for input in ["100.64.1", "100.064.0.1", "100.64.0.256", "100.64.0.1\0.evil", "100.64.0.1:",
                      "100.64.0.1:0", "100.64.0.1:+80", "100.64.0.1:65536", "100.64.0.1:80:81",
                      "[fd7a:115c:a1e0::1", "[fd7a:115c:a1e0::1]x80", "[fd7a:115c:a1e0::1]:",
                      "fd7a:115c:a1e0::1%en0", "https://100.64.0.1", "100.64.0.1@public.example"] {
            XCTAssertNil(PrivateRoute(input), input)
        }
    }
}
