package tech.mehran.groupn.scan

import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.NotFoundException
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader

/**
 * Reads QR codes from the camera's frames with ZXing, on the analysis thread. The bundle's code
 * is the compact `.groupn` JSON in byte mode, so its text is handed on as UTF-8 bytes.
 */
class QrAnalyzer(private val found: (ByteArray) -> Unit) : ImageAnalysis.Analyzer {
    private val reader = QRCodeReader()
    private val hints = mapOf(
        DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
        DecodeHintType.CHARACTER_SET to "UTF-8",
        DecodeHintType.TRY_HARDER to true,
    )

    @Volatile
    private var done = false

    override fun analyze(image: ImageProxy) {
        image.use { frame ->
            if (done) return
            val text = decode(frame) ?: return
            done = true
            found(text.toByteArray(Charsets.UTF_8))
        }
    }

    /** Scanning again after a bundle was refused. */
    fun reset() {
        done = false
    }

    private fun decode(frame: ImageProxy): String? {
        val plane = frame.planes.firstOrNull() ?: return null
        val buffer = plane.buffer
        val luminance = ByteArray(buffer.remaining()).also { buffer.get(it) }
        val source = PlanarYUVLuminanceSource(
            luminance,
            plane.rowStride,
            frame.height,
            0,
            0,
            frame.width,
            frame.height,
            false,
        )
        return try {
            reader.decode(BinaryBitmap(HybridBinarizer(source)), hints).text
        } catch (_: NotFoundException) {
            null
        } catch (_: ReaderException) {
            null
        } finally {
            reader.reset()
        }
    }
}
