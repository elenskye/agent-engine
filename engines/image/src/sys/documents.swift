// 竖排中文、表格识别的垫片：RecognizeDocumentsRequest（macOS 26）只有 Swift 的 async 接口，这里包成同步的 C 函数。
// 由 build.rs 编成静态库，Rust 那半在 sys/documents.rs。
//
// 内存：交进来的图由调用方持有，这里自己再留一份引用；文字和坐标的缓冲归这里，只在 `emit` 调用期间有效，
// 调用方当场复制。两边都不替对方释放。

import CoreGraphics
import Foundation
import Vision

/// 等结果时多久看一次取消。
private let poll = DispatchTimeInterval.milliseconds(50)

/// 一行：UTF-8 文字和长度、置信度、四角（左上、右上、右下、左下的 x、y，归一化、左下原点）、
/// 每个 Unicode 标量的框（x、y、宽、高）和个数（取不全时为 0）。横竖看四角：系统给的方向标记不可靠，
/// 同一页认得全对的几列常有一半标成横排。
public typealias Emit = @convention(c) (
    UnsafeMutableRawPointer, UnsafePointer<UInt8>, Int, Float, UnsafePointer<Double>,
    UnsafePointer<Double>, Int
) -> Void

/// 表格的一格：第几张表（从 0 起）、首行、末行、首列、末列（从 0 起，含末尾）五个数，UTF-8 文字和长度、各行里最低的
/// 置信度（没字是 0）、整格的四角（顺序同上，按字的方向）。
public typealias EmitCell = @convention(c) (
    UnsafeMutableRawPointer, UnsafePointer<Int>, UnsafePointer<UInt8>, Int, Float, UnsafePointer<Double>
) -> Void

private struct Row: Sendable {
    let text: String
    let confidence: Float
    let corners: [Double]
    let boxes: [Double]
}

private struct TableCell: Sendable {
    let place: [Int]
    let text: String
    let confidence: Float
    let corners: [Double]
}

/// 信号量保证先写后读；取消以后调用方不再读。
private final class Answer<T: Sendable>: @unchecked Sendable {
    var found: [T]?
}

/// 函数指针和 `turn` 只在后台那次识别结束时用一次。
private struct Turn: @unchecked Sendable {
    let turn: UnsafeMutableRawPointer
    let release: @convention(c) (UnsafeMutableRawPointer) -> Void
}

@_cdecl("engine_image_documents_available")
public func documentsAvailable() -> Bool {
    if #available(macOS 26.0, *) { return true }
    return false
}

/// 交回 0 成功、1 系统不支持、2 识别失败、3 取消。
/// `release(turn)` 恰好调一次，在识别真正结束以后（取消时可能晚于本函数返回，也可能在别的线程上）；
/// `emit`、`cancelled` 只在本函数返回之前、在调用方的线程上调。
@_cdecl("engine_image_documents_read")
public func documentsRead(
    _ image: UnsafeRawPointer,
    _ languages: UnsafePointer<CChar>,
    _ context: UnsafeMutableRawPointer,
    _ cancelled: @convention(c) (UnsafeMutableRawPointer) -> Bool,
    _ emit: Emit,
    _ turn: UnsafeMutableRawPointer,
    _ release: @convention(c) (UnsafeMutableRawPointer) -> Void
) -> Int32 {
    let turn = Turn(turn: turn, release: release)
    guard #available(macOS 26.0, *) else {
        turn.release(turn.turn)
        return 1
    }
    return wait(image, languages, context, cancelled, turn, rows) { (row: Row) in
        withText(row.text) { base, count in
            emit(
                context, base, count, row.confidence, row.corners, row.boxes,
                row.boxes.count / 4)
        }
    }
}

/// 同上，交回各张表的格子。
@_cdecl("engine_image_documents_tables")
public func documentsTables(
    _ image: UnsafeRawPointer,
    _ languages: UnsafePointer<CChar>,
    _ context: UnsafeMutableRawPointer,
    _ cancelled: @convention(c) (UnsafeMutableRawPointer) -> Bool,
    _ emit: EmitCell,
    _ turn: UnsafeMutableRawPointer,
    _ release: @convention(c) (UnsafeMutableRawPointer) -> Void
) -> Int32 {
    let turn = Turn(turn: turn, release: release)
    guard #available(macOS 26.0, *) else {
        turn.release(turn.turn)
        return 1
    }
    return wait(image, languages, context, cancelled, turn, cells) { (cell: TableCell) in
        withText(cell.text) { base, count in
            emit(context, cell.place, base, count, cell.confidence, cell.corners)
        }
    }
}

private func withText(_ text: String, _ body: (UnsafePointer<UInt8>, Int) -> Void) {
    var text = text
    text.withUTF8 { text in
        if let base = text.baseAddress {
            body(base, text.count)
        } else {
            var empty: UInt8 = 0
            body(&empty, 0)
        }
    }
}

/// 在后台识别，等到结束或取消，再把 `pick` 挑出来的逐个交给 `each`。
@available(macOS 26.0, *)
private func wait<T: Sendable>(
    _ image: UnsafeRawPointer,
    _ languages: UnsafePointer<CChar>,
    _ context: UnsafeMutableRawPointer,
    _ cancelled: @convention(c) (UnsafeMutableRawPointer) -> Bool,
    _ turn: Turn,
    _ pick: @escaping @Sendable ([DocumentObservation]) -> [T],
    _ each: (T) -> Void
) -> Int32 {
    let image = Unmanaged<CGImage>.fromOpaque(image).takeUnretainedValue()
    let languages = String(cString: languages).split(separator: ",").map {
        Locale.Language(identifier: String($0))
    }
    let answer = Answer<T>()
    let done = DispatchSemaphore(value: 0)
    // 在 Swift 的后台线程池里跑，调用方的线程只等信号量，不占池里的线程，不会死锁。
    let task = Task.detached(priority: .userInitiated) {
        answer.found = (try? await recognize(image, languages)).map(pick)
        turn.release(turn.turn)
        done.signal()
    }
    repeat {
        if cancelled(context) {
            task.cancel()
            return 3
        }
    } while done.wait(timeout: .now() + poll) == .timedOut
    guard let found = answer.found else { return 2 }
    found.forEach(each)
    return 0
}

@available(macOS 26.0, *)
private func recognize(
    _ image: CGImage, _ languages: [Locale.Language]
) async throws -> [DocumentObservation] {
    var request = RecognizeDocumentsRequest()
    request.textRecognitionOptions.recognitionLanguages = languages
    request.textRecognitionOptions.automaticallyDetectLanguage = true
    request.barcodeDetectionOptions.enabled = false
    return try await request.perform(on: image)
}

@available(macOS 26.0, *)
@Sendable private func rows(_ found: [DocumentObservation]) -> [Row] {
    found.flatMap(\.document.text.lines).compactMap { line in
        guard let best = line.topCandidates(1).first else { return nil }
        let corners = [line.topLeft, line.topRight, line.bottomRight, line.bottomLeft]
        return Row(
            text: best.string, confidence: line.confidence,
            corners: corners.flatMap { [Double($0.x), Double($0.y)] }, boxes: boxes(best))
    }
}

/// 合并的格子系统只在它的第一行给一次。四角按字的方向从左上角起，转过的图也是。
@available(macOS 26.0, *)
@Sendable private func cells(_ found: [DocumentObservation]) -> [TableCell] {
    found.flatMap(\.document.tables).enumerated().flatMap { index, table in
        table.rows.joined().compactMap { cell -> TableCell? in
            let corners = cell.content.boundingRegion.normalizedPoints
            guard corners.count == 4 else { return nil }
            let lines = cell.content.text.lines
            return TableCell(
                place: [
                    index, cell.rowRange.lowerBound, cell.rowRange.upperBound,
                    cell.columnRange.lowerBound, cell.columnRange.upperBound,
                ],
                text: lines.compactMap { $0.topCandidates(1).first?.string }
                    .joined(separator: "\n"),
                confidence: lines.map(\.confidence).min() ?? 0,
                corners: corners.flatMap { [Double($0.x), Double($0.y)] })
        }
    }
}

@available(macOS 26.0, *)
private func boxes(_ text: RecognizedText) -> [Double] {
    var out: [Double] = []
    let scalars = text.string.unicodeScalars
    for index in scalars.indices {
        guard let box = text.boundingBox(for: index..<scalars.index(after: index))?.boundingBox
        else { return [] }
        out += [box.origin.x, box.origin.y, box.width, box.height].map { Double($0) }
    }
    return out
}
