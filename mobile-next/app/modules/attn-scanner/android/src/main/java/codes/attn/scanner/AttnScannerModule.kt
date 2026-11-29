package codes.attn.scanner

import com.google.mlkit.common.MlKitException
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

class AttnScannerModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("AttnScanner")

    AsyncFunction("scan") { promise: Promise ->
      val activity = appContext.currentActivity ?: throw CodedException("attn has no screen to show the scanner on")
      val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
      GmsBarcodeScanning.getClient(activity, options)
        .startScan()
        .addOnSuccessListener { barcode -> barcode.rawValue?.let { promise.resolve(it) } ?: promise.resolve() }
        .addOnCanceledListener { promise.resolve() }
        .addOnFailureListener { error ->
          if (error.isSystemBack()) promise.resolve() else promise.reject(CodedException(error.message ?: error.toString()))
        }
    }
  }
}

private fun Exception.isSystemBack() = (this as? MlKitException)?.errorCode == MlKitException.INTERNAL
