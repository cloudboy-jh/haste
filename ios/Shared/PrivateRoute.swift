import Foundation
import Network

// Store only the user's literal address. Revalidate on Keychain restore and
// construct a numeric endpoint so DNS can't redirect an allowed destination.
struct PrivateRoute: Equatable {
    let address: String
    let endpoint: NWEndpoint

    init?(_ input: String) {
        let address = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !address.isEmpty, address.utf8.count <= 47 else { return nil }

        let host: NWEndpoint.Host
        let suffix: Substring
        if address.contains(".") {
            let literal = address.prefix { $0 != ":" }
            let octets = literal.split(separator: ".", omittingEmptySubsequences: false)
            guard octets.count == 4,
                  octets.allSatisfy({ !$0.isEmpty && ($0.count == 1 || $0.first != "0") && $0.allSatisfy(\.isNumber) }),
                  let ip = IPv4Address(String(literal)),
                  ip.rawValue[0] == 100, (64...127).contains(ip.rawValue[1]) else { return nil }
            host = .ipv4(ip)
            suffix = address[literal.endIndex...]
        } else {
            let literal: Substring
            if address.first == "[" {
                guard let end = address.firstIndex(of: "]") else { return nil }
                literal = address[address.index(after: address.startIndex)..<end]
                suffix = address[address.index(after: end)...]
            } else {
                literal = address[...]
                suffix = ""
            }
            guard literal.allSatisfy({ $0.isHexDigit || $0 == ":" }),
                  let ip = IPv6Address(String(literal)),
                  ip.rawValue.starts(with: [0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0]) else { return nil }
            host = .ipv6(ip)
        }

        let number: UInt16
        if suffix.isEmpty {
            number = 48978
        } else {
            let digits = suffix.dropFirst()
            guard suffix.first == ":", digits.count <= 5, digits.allSatisfy(\.isNumber),
                  let value = UInt16(digits), value > 0 else { return nil }
            number = value
        }
        guard let port = NWEndpoint.Port(rawValue: number) else { return nil }
        self.address = address
        endpoint = .hostPort(host: host, port: port)
    }
}
