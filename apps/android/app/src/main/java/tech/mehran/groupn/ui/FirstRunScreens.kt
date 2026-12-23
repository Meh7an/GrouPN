package tech.mehran.groupn.ui

import androidx.camera.compose.CameraXViewfinder
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.core.SurfaceRequest
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.lifecycle.awaitInstance
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LocalLifecycleOwner
import java.util.concurrent.Executors
import kotlinx.coroutines.awaitCancellation
import tech.mehran.groupn.Strings
import tech.mehran.groupn.scan.QrAnalyzer
import tech.mehran.groupn.ui.theme.AddressStyle
import tech.mehran.groupn.ui.theme.LocalTunnelColors
import uniffi.mobile_core.BundleKind
import uniffi.mobile_core.BundlePreview
import uniffi.mobile_core.Profile

/** The GrouPN mark: the route G with its teal node (the brand's mark, drawn). */
@Composable
fun Logo(modifier: Modifier = Modifier) {
    val teal = LocalTunnelColors.current.tunnel
    Canvas(modifier.size(48.dp).semantics { contentDescription = Strings.APP }) {
        val unit = size.minDimension / 48f
        val stroke = Stroke(width = 5f * unit, cap = StrokeCap.Round)
        drawArc(teal, 0f, 315f, false, Offset(10f * unit, 10f * unit), Size(28f * unit, 28f * unit), style = stroke)
        drawLine(teal, Offset(38f * unit, 24f * unit), Offset(24f * unit, 24f * unit), 5f * unit, StrokeCap.Round)
        drawCircle(teal, 4f * unit, Offset(24f * unit, 24f * unit))
    }
}

/** A full-height page with the canvas's padding and the primary actions at the bottom. */
@Composable
fun Page(top: Int = 64, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier
            .fillMaxSize()
            .systemBarsPadding()
            .padding(start = 24.dp, end = 24.dp, top = top.dp, bottom = 24.dp),
        content = content,
    )
}

@Composable
fun BigButton(text: String, onClick: () -> Unit, tonal: Boolean = false, icon: ImageVector? = null, enabled: Boolean = true) {
    val modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp)
    val label: @Composable () -> Unit = {
        icon?.let { Icon(it, null, Modifier.size(20.dp).padding(end = 0.dp)); Spacer(Modifier.width(8.dp)) }
        Text(text, style = MaterialTheme.typography.titleMedium)
    }
    if (tonal) {
        FilledTonalButton(onClick, modifier, enabled, shape = CircleShape) { label() }
    } else {
        Button(onClick, modifier, enabled, shape = CircleShape) { label() }
    }
}

@Composable
private fun Badge(icon: ImageVector, error: Boolean) {
    val tunnel = LocalTunnelColors.current
    val background = if (error) tunnel.downContainer else MaterialTheme.colorScheme.secondaryContainer
    val tint = if (error) tunnel.down else MaterialTheme.colorScheme.onSecondaryContainer
    Box(Modifier.size(64.dp).background(background, CircleShape), contentAlignment = Alignment.Center) {
        Icon(icon, null, Modifier.size(32.dp), tint = tint)
    }
}

/** Scans a bundle: the first run's, or, with `back`, one more hub's. */
@Composable
fun ScanScreen(
    cameraAllowed: Boolean,
    askCamera: () -> Unit,
    openFile: () -> Unit,
    scanned: (ByteArray) -> Unit,
    back: (() -> Unit)? = null,
) {
    Page(top = if (back == null) 32 else 16) {
        if (back == null) Logo() else IconButton(back) { Icon(GroupnIcons.Back, Strings.BACK) }
        Text(
            if (back == null) Strings.ADD_THIS_PHONE else Strings.ADD_HUB,
            Modifier.padding(top = if (back == null) 20.dp else 8.dp, bottom = 8.dp).semantics { heading() },
            style = MaterialTheme.typography.headlineLarge,
        )
        Text(
            if (back == null) Strings.ADD_THIS_PHONE_BODY else Strings.ADD_HUB_BODY,
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Box(
            Modifier
                .padding(top = 24.dp)
                .fillMaxWidth()
                .height(340.dp)
                .background(Color(0xFF2E3036), RoundedCornerShape(28.dp))
                .semantics { contentDescription = Strings.CAMERA_VIEW },
            contentAlignment = Alignment.Center,
        ) {
            if (cameraAllowed) {
                CameraScanner(scanned, Modifier.fillMaxSize())
                Text(
                    Strings.POINT_THE_CAMERA,
                    Modifier.align(Alignment.BottomCenter).padding(bottom = 20.dp),
                    color = Color(0xFFE2E2E9),
                )
            } else {
                Column(Modifier.padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(Strings.CAMERA_NEEDED, color = Color(0xFFE2E2E9), textAlign = TextAlign.Center)
                    Spacer(Modifier.height(16.dp))
                    FilledTonalButton(askCamera) { Text(Strings.ALLOW_CAMERA) }
                }
            }
        }
        Spacer(Modifier.weight(1f))
        BigButton(Strings.OPEN_A_BUNDLE_FILE, openFile, tonal = true, icon = GroupnIcons.File)
        Text(
            Strings.NO_BUNDLE_YET,
            Modifier.fillMaxWidth().padding(top = 8.dp),
            textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** The back camera's preview with ZXing on its frames; `scanned` runs on the main thread. */
@Composable
private fun CameraScanner(scanned: (ByteArray) -> Unit, modifier: Modifier) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    var request by remember { mutableStateOf<SurfaceRequest?>(null) }
    val executor = remember { Executors.newSingleThreadExecutor() }
    val analyzer = remember { QrAnalyzer { bytes -> context.mainExecutor.execute { scanned(bytes) } } }
    DisposableEffect(Unit) { onDispose { executor.shutdown() } }
    LaunchedEffect(owner) {
        val provider = ProcessCameraProvider.awaitInstance(context)
        val preview = Preview.Builder().build().apply { setSurfaceProvider { request = it } }
        val analysis = ImageAnalysis.Builder()
            .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
            .build()
            .apply { setAnalyzer(executor, analyzer) }
        provider.unbindAll()
        provider.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
        try {
            awaitCancellation()
        } finally {
            provider.unbindAll()
        }
    }
    request?.let { CameraXViewfinder(surfaceRequest = it, modifier = modifier) }
}

@Composable
fun ReviewScreen(
    preview: BundlePreview,
    profile: Profile,
    error: String?,
    back: () -> Unit,
    pick: (Profile) -> Unit,
    import: () -> Unit,
) {
    Page(top = 16) {
        IconButton(back, Modifier.padding(start = 0.dp)) { Icon(GroupnIcons.Back, Strings.BACK_TO_SCAN) }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
            Text(Strings.CHECK_THIS_BUNDLE, Modifier.padding(top = 8.dp, bottom = 8.dp).semantics { heading() }, style = MaterialTheme.typography.headlineLarge)
            Text(Strings.CHECK_THIS_BUNDLE_BODY, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.height(20.dp))
            Fact(Strings.DEVICE, "${preview.name} · ${Strings.ANDROID_PHONE}", RoundedCornerShape(24.dp, 24.dp, 8.dp, 8.dp))
            Spacer(Modifier.height(2.dp))
            Fact(Strings.ADDRESS, preview.address, RoundedCornerShape(8.dp), mono = true)
            Spacer(Modifier.height(2.dp))
            Fact(Strings.PROFILES, "LAN, Internet, Full", RoundedCornerShape(8.dp, 8.dp, 24.dp, 24.dp))
            Text(Strings.START_WITH, Modifier.padding(top = 20.dp, bottom = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            ProfileButtons(profile, enabled = true, pick)
            Row(Modifier.padding(top = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(GroupnIcons.Lock, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(Strings.KEYS_STAY, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            error?.let { Text(it, Modifier.padding(top = 16.dp), color = LocalTunnelColors.current.down) }
        }
        BigButton(Strings.IMPORT_AND_CONNECT, import)
    }
}

@Composable
fun Fact(label: String, value: String, shape: RoundedCornerShape, mono: Boolean = false) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, shape = shape, modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp)) {
            Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(value, style = if (mono) AddressStyle else MaterialTheme.typography.titleMedium)
        }
    }
}

/** LAN, Internet, Full as one segmented choice (the canvas's button group). */
@Composable
fun ProfileButtons(selected: Profile?, enabled: Boolean, pick: (Profile) -> Unit) {
    val profiles = listOf(Profile.LAN, Profile.INTERNET, Profile.FULL)
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
        profiles.forEachIndexed { index, profile ->
            SegmentedButton(
                selected = profile == selected,
                onClick = { pick(profile) },
                enabled = enabled,
                shape = SegmentedButtonDefaults.itemShape(index, profiles.size),
                icon = {},
            ) {
                Text(StatusText.profileName(profile))
            }
        }
    }
}

@Composable
fun WrongBundleScreen(preview: BundlePreview?, scanAgain: () -> Unit, openFile: () -> Unit) {
    val (title, body) = when (preview?.kind) {
        null, BundleKind.GROUPN_PHONE -> Strings.NOT_A_BUNDLE_TITLE to Strings.NOT_A_BUNDLE_BODY
        BundleKind.COMPUTER -> Strings.FOR_A_COMPUTER_TITLE to Strings.forAComputerBody(preview.name)
        BundleKind.SING_BOX_PHONE -> Strings.FOR_SING_BOX_TITLE to Strings.forSingBoxBody(preview.name)
    }
    Page {
        Badge(GroupnIcons.Alert, error = true)
        Text(title, Modifier.padding(top = 20.dp, bottom = 8.dp).semantics { heading() }, style = MaterialTheme.typography.headlineLarge)
        Text(body, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.weight(1f))
        BigButton(Strings.SCAN_AGAIN, scanAgain)
        Spacer(Modifier.height(8.dp))
        BigButton(Strings.OPEN_A_BUNDLE_FILE, openFile, tonal = true)
    }
}

@Composable
fun VpnPermissionScreen(setUp: () -> Unit) {
    Page {
        Badge(GroupnIcons.Key, error = false)
        Text(Strings.VPN_TITLE, Modifier.padding(top = 20.dp, bottom = 8.dp).semantics { heading() }, style = MaterialTheme.typography.headlineLarge)
        Text(Strings.VPN_BODY, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.weight(1f))
        BigButton(Strings.SET_UP_THE_VPN, setUp)
    }
}

@Composable
fun VpnRefusedScreen(tryAgain: () -> Unit, openSettings: () -> Unit) {
    Page {
        Badge(GroupnIcons.Key, error = true)
        Text(Strings.VPN_REFUSED_TITLE, Modifier.padding(top = 20.dp, bottom = 8.dp).semantics { heading() }, style = MaterialTheme.typography.headlineLarge)
        Text(Strings.VPN_REFUSED_BODY, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.weight(1f))
        BigButton(Strings.TRY_AGAIN, tryAgain)
        Spacer(Modifier.height(8.dp))
        BigButton(Strings.OPEN_VPN_SETTINGS, openSettings, tonal = true)
    }
}
