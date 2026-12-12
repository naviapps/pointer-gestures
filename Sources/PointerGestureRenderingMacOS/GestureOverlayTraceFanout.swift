import CoreGraphics
import Foundation
import PointerGestureRecognition
import PointerGestureRendering

/// A display-filtered trace snapshot and its cancellable, main-actor updates.
@MainActor
public struct GestureOverlayWindowTraceSource {
  /// The filtered trace captured when the source was created.
  public let initialTrace: GestureOverlayTrace?
  /// Whether a newly bound renderer must immediately discard earlier presentation.
  public let initiallyDiscardsPendingPresentation: Bool
  /// Primary-first AppKit frames defining the CGEvent display coordinate space.
  public let screenFrames: [CGRect]
  /// Registers distinct updates; a change since the initial snapshot is delivered synchronously.
  /// The Boolean requests immediate discard of visible/pending presentation,
  /// including when the filtered trace is already `nil`.
  /// Retain the returned token. Cancellation is synchronous and reentrant-safe.
  public let observe:
    @MainActor (@escaping @MainActor @Sendable (GestureOverlayTrace?, Bool) -> Void)
      -> GestureObservationToken
}

@MainActor
final class GestureOverlayTraceFanout {
  private struct Publication: Equatable, Sendable {
    let trace: GestureOverlayTrace?
    let discard: Bool
  }

  private let screenFrames: [CGRect]
  private var latest = Publication(trace: nil, discard: false)
  private let subscribers = GestureObservationList<Publication>()
  private var publicationRevision: UInt64 = 0
  private var traceObservation: GestureObservationToken?
  private var isStopped = false
  private let traceConverter = GestureOverlayTraceConverter()

  init(
    gestureRecognizer: any GestureRecognizerObserving,
    screenFrames: [CGRect]
  ) {
    self.screenFrames = screenFrames
    // Observation synchronously supplies the initial trace.
    traceObservation = gestureRecognizer.observeTrace { [weak self] trace in
      guard let self else { return }
      publish(
        .init(trace: traceConverter.convert(trace), discard: trace.discardsPendingPresentation))
    }
  }

  isolated deinit { stop() }

  func stop() {
    guard !isStopped else { return }
    isStopped = true
    let observation = traceObservation
    traceObservation = nil
    publicationRevision &+= 1
    subscribers.cancelAll()
    observation?.cancel()
  }

  func source(
    visibleIn screenFrame: CGRect,
    lineWidth: CGFloat
  ) -> GestureOverlayWindowTraceSource {
    let displayCoordinateFrame = GestureOverlayWindow.displayCoordinateFrame(
      for: screenFrame,
      screenFrames: screenFrames
    )
    let traceFilter = GestureOverlayTraceFilter(
      displayCoordinateFrame: displayCoordinateFrame,
      lineWidth: lineWidth
    )
    let initial = Publication(
      trace: traceFilter.filteredTrace(latest.trace), discard: latest.discard)
    return GestureOverlayWindowTraceSource(
      initialTrace: initial.trace,
      initiallyDiscardsPendingPresentation: initial.discard,
      screenFrames: screenFrames,
      observe: { [weak self] handler in
        guard let self, !isStopped else { return GestureObservationToken {} }
        return subscribers.observe(
          latest, distinct: true, lastDelivered: initial,
          project: { .init(trace: traceFilter.filteredTrace($0.trace), discard: $0.discard) },
          handler: { handler($0.trace, $0.discard) })
      }
    )
  }

  private func publish(_ publication: Publication) {
    guard !isStopped, latest != publication else { return }
    latest = publication
    publicationRevision &+= 1
    let revision = publicationRevision

    for subscriber in subscribers.observers {
      guard publicationRevision == revision else { return }
      subscriber.deliver(publication)
    }
  }
}
