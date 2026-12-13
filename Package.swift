// swift-tools-version: 6.3
import PackageDescription

let frameworkRelease = "https://github.com/naviapps/pointer-gestures/releases/download/v0.1.0"

func nativeFramework(_ name: String, checksum: String) -> Target {
  if Context.environment["SDK_TOOLING_LOCAL_FRAMEWORKS"] == "1" {
    return .binaryTarget(name: name, path: "Artifacts/\(name).xcframework")
  }
  return .binaryTarget(
    name: name,
    url: "\(frameworkRelease)/\(name).xcframework.zip",
    checksum: checksum)
}

let package = Package(
  name: "PointerGestures",
  platforms: [.macOS(.v26)],
  products: [
    .library(name: "PointerGestureRecognition", targets: ["PointerGestureRecognition"]),
    .library(
      name: "PointerGestureRecognitionMacOS",
      targets: ["PointerGestureRecognitionMacOS"]),
    .library(name: "PointerGestureRendering", targets: ["PointerGestureRendering"]),
    .library(name: "PointerGestureRenderingSwiftUI", targets: ["PointerGestureRenderingSwiftUI"]),
    .library(name: "PointerGestureRenderingMacOS", targets: ["PointerGestureRenderingMacOS"]),
  ],
  targets: [
    nativeFramework(
      "CPointerGestureRecognition",
      checksum: "67d5a276f88d45dd80820872ea7645e0c137925828ff2db8924a93e867f39447"),
    nativeFramework(
      "CPointerGestureRendering",
      checksum: "2df6073825602ef054fe691f621d29f8fd1b37e7ee967e84ed6ee310252a7028"),
    .target(name: "PointerGestureRecognition", dependencies: ["CPointerGestureRecognition"]),
    .target(
      name: "PointerGestureRecognitionMacOS", dependencies: ["PointerGestureRecognition"]),
    .target(
      name: "PointerGestureRendering",
      dependencies: ["CPointerGestureRendering", "PointerGestureRecognition"]),
    .target(
      name: "PointerGestureRenderingSwiftUI",
      dependencies: ["PointerGestureRendering", "PointerGestureRecognition"]),
    .target(
      name: "PointerGestureRenderingMacOS",
      dependencies: [
        "PointerGestureRendering", "PointerGestureRenderingSwiftUI", "PointerGestureRecognition",
      ]),
    .testTarget(
      name: "PointerGestureRecognitionTests",
      dependencies: ["CPointerGestureRecognition", "PointerGestureRecognition"]),
    .testTarget(
      name: "PointerGestureRecognitionMacOSTests",
      dependencies: ["PointerGestureRecognition", "PointerGestureRecognitionMacOS"]),
    .testTarget(
      name: "PointerGestureRenderingTests",
      dependencies: [
        "CPointerGestureRendering", "PointerGestureRecognition", "PointerGestureRendering",
      ]),
    .testTarget(
      name: "PointerGestureRenderingMacOSTests",
      dependencies: [
        "PointerGestureRenderingMacOS", "PointerGestureRendering",
        "PointerGestureRenderingSwiftUI", "PointerGestureRecognition",
      ]),
    .testTarget(
      name: "PointerGestureRenderingSwiftUITests",
      dependencies: [
        "PointerGestureRendering", "PointerGestureRenderingSwiftUI", "PointerGestureRecognition",
      ]),
  ]
)
