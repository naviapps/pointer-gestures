@MainActor
final class GestureRecognizerObservationCenter {
  private let snapshots = GestureObservationList<GestureRecognizerState>()
  private let traces = GestureObservationList<GestureRecognizerState.Trace>()
  private var snapshotNotificationTask: Task<Void, Never>?
  private var pendingSnapshotNotifications: [SnapshotNotification] = []
  private var pendingCurrentSnapshot: SnapshotNotification?

  func observeSnapshot(
    currentState: GestureRecognizerState,
    handler: @escaping @MainActor @Sendable (GestureRecognizerState) -> Void
  ) -> GestureObservationToken {
    snapshots.observe(currentState, handler: handler)
  }

  func observeTrace(
    currentTrace: GestureRecognizerState.Trace,
    handler: @escaping @MainActor @Sendable (GestureRecognizerState.Trace) -> Void
  ) -> GestureObservationToken {
    traces.observe(currentTrace, distinct: true, handler: handler)
  }

  func scheduleSnapshot(_ state: GestureRecognizerState, retainingTransition: Bool = false) {
    guard !snapshots.observers.isEmpty else { return }
    let notification = SnapshotNotification(state: state, observers: snapshots.observers)
    pendingCurrentSnapshot = notification
    if retainingTransition { append(notification) }
    scheduleFlushIfNeeded()
  }

  func discardPendingVisibleTraceSnapshots() {
    pendingSnapshotNotifications.removeAll { $0.state.trace.isVisible }
  }

  func deliverTrace(
    _ trace: GestureRecognizerState.Trace,
    where shouldDeliver: (Bool) -> Bool
  ) {
    for observer in traces.observers
    where shouldDeliver(observer.lastDistinctValue?.isVisible == true) {
      observer.deliver(trace)
    }
  }

  private func scheduleFlushIfNeeded() {
    guard snapshotNotificationTask == nil else { return }
    snapshotNotificationTask = Task { @MainActor [weak self] in
      guard !Task.isCancelled else { return }
      self?.flush()
    }
  }

  private func flush() {
    snapshotNotificationTask = nil
    if let pendingCurrentSnapshot,
      pendingSnapshotNotifications.last?.state != pendingCurrentSnapshot.state
    {
      append(pendingCurrentSnapshot)
    }
    let notifications = pendingSnapshotNotifications
    pendingSnapshotNotifications = []
    self.pendingCurrentSnapshot = nil

    for notification in notifications {
      for observer in notification.observers { observer.deliver(notification.state) }
    }
  }

  private func append(_ notification: SnapshotNotification) {
    if notification.state.trace.isVisible,
      let previous = pendingSnapshotNotifications.last,
      previous.state.trace.isVisible,
      previous.observers.elementsEqual(notification.observers, by: { $0 === $1 })
    {
      pendingSnapshotNotifications[pendingSnapshotNotifications.count - 1] = notification
    } else {
      pendingSnapshotNotifications.append(notification)
    }
  }
}

private struct SnapshotNotification {
  let state: GestureRecognizerState
  let observers: [GestureObserver<GestureRecognizerState>]
}

@MainActor
package final class GestureObservationList<Value: Equatable & Sendable> {
  package private(set) var observers: [GestureObserver<Value>] = []

  package init() {}

  package func observe(
    _ initial: Value, distinct: Bool = false,
    lastDelivered: Value? = nil,
    project: (@MainActor @Sendable (Value) -> Value)? = nil,
    handler: @escaping @MainActor @Sendable (Value) -> Void
  ) -> GestureObservationToken {
    let observer = GestureObserver(
      distinct: distinct, lastDelivered: lastDelivered, project: project, handler: handler)
    observers.append(observer)
    observer.deliver(initial)
    return GestureObservationToken { [weak self, weak observer] in
      guard let observer else { return }
      self?.observers.removeAll { $0 === observer }
      // Pending arrays share these slots. Clearing the handler also cancels their deliveries.
      observer.cancel()
    }
  }

  package func cancelAll() {
    let pending = observers
    observers.removeAll()
    for observer in pending { observer.cancel() }
  }
}

@MainActor
package final class GestureObserver<Value: Equatable & Sendable> {
  private let distinct: Bool
  private let project: (@MainActor @Sendable (Value) -> Value)?
  private var handler: (@MainActor @Sendable (Value) -> Void)?
  private(set) var lastDistinctValue: Value?

  init(
    distinct: Bool, lastDelivered: Value? = nil,
    project: (@MainActor @Sendable (Value) -> Value)? = nil,
    handler: @escaping @MainActor @Sendable (Value) -> Void
  ) {
    self.distinct = distinct
    self.project = project
    lastDistinctValue = lastDelivered
    self.handler = handler
  }

  package func deliver(_ value: Value) {
    guard handler != nil else { return }
    let value = project?(value) ?? value
    guard let handler else { return }
    if distinct {
      guard lastDistinctValue != value else { return }
      lastDistinctValue = value
    }
    handler(value)
  }

  func cancel() {
    handler = nil
    lastDistinctValue = nil
  }
}
