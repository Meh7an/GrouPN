import Darwin
import os

/// The memory iOS counts against the extension, which it ends at 50 MiB, in bytes.
public struct Memory: Codable, Equatable, Sendable {
    public var used: UInt64
    /// The most this process has used.
    public var peak: UInt64
    /// What iOS says is left.
    public var left: UInt64

    static func now() -> Memory? {
        var info = task_vm_info_data_t()
        let words = MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size
        var count = mach_msg_type_number_t(words)
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: words) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { return nil }
        return Memory(
            used: info.phys_footprint, peak: UInt64(max(0, info.ledger_phys_footprint_peak)),
            left: UInt64(os_proc_available_memory()))
    }
}
