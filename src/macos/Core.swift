import Foundation

struct Catalogue: Decodable {
    let books: [String]
    let notes: [String]
    let book: Int
    let canRemoveBook: Bool
    let note: Int?
    let title: String?
    let leaf: String
    let folder: String
}

struct Document: Decodable {
    let path: String?
    let text: String?
    let encoding: String
    let eol: String
    let catalogue: Catalogue?
    let view: String?
}

struct Preview: Decodable {
    let rtf: String
    let tasks: [TaskMarker]
    let images: [ImageLink]
}

struct TaskMarker: Decodable {
    let line: Int
    let offset: Int
    let checked: Bool
    init(from decoder: Decoder) throws {
        var values = try decoder.unkeyedContainer()
        line = try values.decode(Int.self)
        offset = try values.decode(Int.self)
        checked = try values.decode(Bool.self)
    }
}

struct Replacement: Decodable {
    let text: String
    let start: Int
    let end: Int
}

struct ResultInfo: Decodable {
    let conflict: Bool?
    let catalogue: Catalogue?
    let path: String?
}

struct EditorError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

final class Core {
    private struct ErrorInfo: Decodable { let error: String? }
    private let editor = nx_create()
    deinit { nx_destroy(editor) }

    func navigation(in size: CGSize) -> PaneSizes {
        nx_navigation(editor, Int32(size.width), Int32(size.height))
    }

    func resizeNavigation(in size: CGSize, first: Bool, position: CGFloat) {
        nx_resize_navigation(editor, Int32(size.width), Int32(size.height), first, Int32(position.rounded()))
    }

    func stackLists(_ stacked: Bool) { nx_stack_lists(editor, stacked) }

    func call<T: Decodable>(_ op: String, _ args: [String: Any] = [:], text: String = "") throws -> T {
        guard !text.utf8.contains(0) else {
            throw EditorError(message: "널 문자가 있는 문서는 저장할 수 없습니다.")
        }
        var request = args
        request["op"] = op
        let json = try JSONSerialization.data(withJSONObject: request)
        let reply = nx_request(editor, String(decoding: json, as: UTF8.self), text)
        defer { nx_release(reply) }
        let data = Data(bytesNoCopy: reply, count: strlen(reply), deallocator: .none)
        let decoder = JSONDecoder()
        if let error = try decoder.decode(ErrorInfo.self, from: data).error {
            throw EditorError(message: error)
        }
        return try decoder.decode(T.self, from: data)
    }
}
