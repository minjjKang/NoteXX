import AppKit

extension Core {
    func dateText(_ pattern: String, now: Date = Date()) throws -> String {
        if pattern.isEmpty {
            let time = now.formatted(date: .omitted, time: .shortened)
            let date = now.formatted(date: .numeric, time: .omitted)
            return "\(time) \(date)"
        }
        let calendar = Calendar(identifier: .gregorian)
        let parts = [Calendar.Component.year, .month, .day, .hour, .minute, .second]
            .map { calendar.component($0, from: now) }
        struct Formatted: Decodable { let text: String }
        let result: Formatted = try call("formatDate", ["parts": parts], text: pattern)
        return result.text
    }
}
