import Metal

let fallback = MTLCreateSystemDefaultDevice()
let devices = MTLCopyAllDevices()
print("devices: \(devices.count), default: \(fallback?.name ?? "none")")
let families: [(String, MTLGPUFamily)] = [
    ("apple1", .apple1), ("apple2", .apple2), ("apple3", .apple3), ("apple4", .apple4), ("apple5", .apple5),
    ("apple6", .apple6), ("apple7", .apple7), ("apple8", .apple8), ("apple9", .apple9), ("mac2", .mac2),
    ("common1", .common1), ("common2", .common2), ("common3", .common3), ("metal3", .metal3),
]
for d in devices.isEmpty ? [fallback].compactMap({ $0 }) : devices {
    print("name: \(d.name)")
    print("  low power \(d.isLowPower), headless \(d.isHeadless), removable \(d.isRemovable), unified memory \(d.hasUnifiedMemory)")
    print("  families: \(families.filter { d.supportsFamily($0.1) }.map { $0.0 }.joined(separator: " "))")
    print("  max buffer \(d.maxBufferLength >> 20) MiB, working set \(d.recommendedMaxWorkingSetSize >> 20) MiB")
    print("  argument buffers tier \(d.argumentBuffersSupport.rawValue + 1), ray tracing \(d.supportsRaytracing), 32-bit float filtering \(d.supports32BitFloatFiltering), BC textures \(d.supportsBCTextureCompression)")
    print("  counter sets: \(d.counterSets?.map { $0.name }.joined(separator: " ") ?? "none")")
}
