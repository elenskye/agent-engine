// 竖排中文识别的垫片：RecognizeDocumentsRequest（macOS 26）只有 Swift 的 async 接口，这里包成同步的 C 函数。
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

private struct Row: Sendable {
    let text: String
    let confidence: Float
    let corners: [Double]
    let boxes: [Double]
}

/// 信号量保证先写后读；取消以后调用方不再读。
private final class Answer: @unchecked Sendable {
    var rows: [Row]?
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
    let image = Unmanaged<CGImage>.fromOpaque(image).takeUnretainedValue()
    let languages = String(cString: languages).split(separator: ",").map {
        Locale.Language(identifier: String($0))
    }
    let answer = Answer()
    let done = DispatchSemaphore(value: 0)
    // 在 Swift 的后台线程池里跑，调用方的线程只等信号量，不占池里的线程，不会死锁。
    let task = Task.detached(priority: .userInitiated) {
        answer.rows = try? await recognize(image, languages)
        turn.release(turn.turn)
        done.signal()
    }
    repeat {
        if cancelled(context) {
            task.cancel()
            return 3
        }
    } while done.wait(timeout: .now() + poll) == .timedOut
    guard let rows = answer.rows else { return 2 }
    for row in rows {
        var text = row.text
        text.withUTF8 { text in
            guard let base = text.baseAddress else { return }
            emit(
                context, base, text.count, row.confidence, row.corners, row.boxes,
                row.boxes.count / 4)
        }
    }
    return 0
}

@available(macOS 26.0, *)
private func recognize(_ image: CGImage, _ languages: [Locale.Language]) async throws -> [Row] {
    var request = RecognizeDocumentsRequest()
    request.textRecognitionOptions.recognitionLanguages = languages
    request.textRecognitionOptions.automaticallyDetectLanguage = true
    request.barcodeDetectionOptions.enabled = false
    var rows: [Row] = []
    for observation in try await request.perform(on: image) {
        for line in observation.document.text.lines {
            guard let best = line.topCandidates(1).first else { continue }
            let corners = [line.topLeft, line.topRight, line.bottomRight, line.bottomLeft]
            rows.append(
                Row(
                    text: best.string, confidence: line.confidence,
                    corners: corners.flatMap { [Double($0.x), Double($0.y)] },
                    boxes: boxes(best)))
        }
    }
    return rows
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
