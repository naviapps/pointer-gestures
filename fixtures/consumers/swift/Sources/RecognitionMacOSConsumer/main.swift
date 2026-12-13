import CoreGraphics
import PointerGestureRecognition
import PointerGestureRecognitionMacOS

let point = CGPoint(x: 10, y: 20)
precondition(GesturePoint(point).cgPoint == point)
let tap = GestureEventTap(capturedButtons: [])
let source: any GestureEventSource = tap
precondition(!source.start { _ in .consume })
let emptyDrag = GestureReplayRequest.drag(button: .primary, points: [])
precondition(!tap.enqueueReplay(emptyDrag) { _ in fatalError("Empty replay offered for delivery") })
tap.stop()

print("PointerGestureRecognitionMacOS imported")
