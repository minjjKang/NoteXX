import CryptoKit
// Verify the generated Sparkle feed and its archive using only the embedded public key.
import Foundation

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(EXIT_FAILURE)
}

func verify() throws {
    let args = CommandLine.arguments
    guard args.count == 5, let data = Data(base64Encoded: args[1]) else { fail("서명 확인 인수를 확인해 주세요.") }
    let key = try Curve25519.Signing.PublicKey(rawRepresentation: data)
    let feed = try Data(contentsOf: URL(fileURLWithPath: args[2]))
    let archive = try Data(contentsOf: URL(fileURLWithPath: args[3]))
    let marker = Data("<!-- sparkle-signatures:".utf8)
    guard let start = feed.range(of: marker, options: .backwards)?.lowerBound,
        let raw = String(decoding: feed[start...], as: UTF8.self).split(separator: "\n").first(where: {
            $0.hasPrefix("edSignature: ")
        }),
        let signature = Data(base64Encoded: String(raw.dropFirst("edSignature: ".count))),
        key.isValidSignature(signature, for: feed[..<start])
    else {
        fail("업데이트 목록 서명이 일치하지 않습니다.")
    }
    let xml = try XMLDocument(data: feed)
    guard let enclosure = try xml.nodes(forXPath: "//enclosure").first as? XMLElement,
        let value = enclosure.attribute(forName: "sparkle:edSignature")?.stringValue,
        let signature = Data(base64Encoded: value),
        key.isValidSignature(signature, for: archive),
        enclosure.attribute(forName: "length")?.stringValue == String(archive.count),
        enclosure.attribute(forName: "url")?.stringValue == args[4]
    else {
        fail("업데이트 파일, 서명 또는 주소가 일치하지 않습니다.")
    }
    print("업데이트 목록과 앱 서명 확인 완료")
}
do { try verify() } catch { fail(error.localizedDescription) }
