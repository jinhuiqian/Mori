package dev.mori

import android.Manifest
import android.app.KeyguardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.view.Surface
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.FocusMeteringAction
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.Preview
import androidx.camera.core.UseCaseGroup
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.first
import java.io.File
import java.util.UUID

/** The paired computer is resolved locally. Only the shutter sends a photo. */
class CameraSendActivity : ComponentActivity() {
    companion object {
        private const val COMPUTER = "computer"
        private const val WORKSPACE = "workspace"
        internal fun forWorkspace(context: android.content.Context, owner: HomeScope) =
            Intent(context, CameraSendActivity::class.java)
                .putExtra(COMPUTER, owner.peer)
                .putExtra(WORKSPACE, owner.generation)
    }
    private val connection = "camera-" + UUID.randomUUID()
    private lateinit var preview: PreviewView
    private var provider: ProcessCameraProvider? = null
    private var camera: Camera? = null
    private var previewCase: Preview? = null
    private var capture by mutableStateOf<ImageCapture?>(null)
    private var peer by mutableStateOf("")
    private var generation = -1L
    private var destination by mutableStateOf("")
    private var panel by mutableStateOf(CameraPanel())
    private fun dispatch(event: CameraEvent) { panel = panel.apply(event) }
    private var delivery by mutableStateOf<CameraDelivery?>(null)
    private var retryable by mutableStateOf<OutgoingJob?>(null)
    private var retrying by mutableStateOf(false)
    private var observing by mutableStateOf(false)
    private fun forgetReceipt() {
        delivery = null
        retryable = null
    }
    private var starting = false
    private var focusCue by mutableStateOf<CameraFocusCue?>(null)
    private val permission = registerForActivityResult(ActivityResultContracts.RequestPermission()) {
        dispatch(if (it) CameraEvent.Granted else CameraEvent.Denied)
        if (it) startCamera()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        preview = PreviewView(this).apply {
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            scaleType = PreviewView.ScaleType.FIT_CENTER
            val tap = CameraTap(ViewConfiguration.get(context).scaledTouchSlop)
            setOnTouchListener { v, event ->
                when(event.actionMasked){
                    MotionEvent.ACTION_DOWN -> tap.begin(event.x,event.y)
                    MotionEvent.ACTION_MOVE -> tap.move(event.x,event.y)
                    MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_CANCEL -> tap.cancel()
                    MotionEvent.ACTION_UP -> if(tap.end(event.x,event.y)){
                        focusAt(event.x,event.y)
                        v.performClick()
                    }
                }
                true
            }
        }
        setContent { MoriTheme { Viewfinder() } }
        lifecycleScope.launch {
            val pair = withContext(Dispatchers.IO) {
                runCatching {
                    synchronized(Bridge) {
                        if (!Bridge.paired(this@CameraSendActivity)) return@synchronized null
                        val id = transferPeer(this@CameraSendActivity)
                        RememberedComputers.load(this@CameraSendActivity)
                        val name = RememberedComputers.rows.value.firstOrNull { it.id == id }?.name.orEmpty()
                        Triple(id, Bridge.presentationGeneration.get(), name.ifBlank { "已配对电脑" })
                    }
                }.getOrNull()
            }
            if (pair == null) {
                dispatch(CameraEvent.NoPeer)
                return@launch
            }
            if (intent.getStringExtra(COMPUTER) != pair.first ||
                intent.getLongExtra(WORKSPACE, -1L) != pair.second ||
                Bridge.presentationGeneration.get() != pair.second) {
                dispatch(CameraEvent.PeerChanged)
                return@launch
            }
            generation = pair.second
            peer = pair.first
            destination = pair.third
            if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) startCamera()
            else permission.launch(Manifest.permission.CAMERA)
        }
    }

    private fun focusAt(x:Float,y:Float){
        val lens = camera ?: return
        if(!observing || !hasWindowFocus() || !current() || panel.working || retrying || panel.error.isNotEmpty())return
        val pending = runCatching {
            val point = preview.meteringPointFactory.createPoint(x,y)
            val action = FocusMeteringAction.Builder(point).build()
            if (!lens.cameraInfo.isFocusMeteringSupported(action)) return
            lens.cameraControl.startFocusAndMetering(action)
        }.getOrNull() ?: return
        val cue = CameraFocusCue(x,y)
        focusCue=cue
        pending.addListener({
            if (focusCue===cue && camera===lens && current() && observing){
                cue.focused = runCatching { pending.get().isFocusSuccessful }.getOrDefault(false)
            }
        },mainExecutor)
    }

    override fun onResume() {
        super.onResume()
        observing = true
        ForegroundConnection.acquire(this, connection)
        if (peer.isNotEmpty() && generation != Bridge.presentationGeneration.get()) {
            dispatch(CameraEvent.PeerChanged)
            releaseCamera()
        } else if (panel.permissionDenied && checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            dispatch(CameraEvent.Granted)
            startCamera()
        }
    }

    override fun onStop() {
        observing = false
        focusCue=null
        ForegroundConnection.release(connection)
        super.onStop()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        focusCue=null
        preview.post { capture?.targetRotation = preview.display?.rotation ?: Surface.ROTATION_0 }
    }

    private fun current(): Boolean =
        peer.isNotEmpty() && generation == Bridge.presentationGeneration.get() &&
            RememberedComputers.active.value == peer

    private fun startCamera() {
        if (starting || isDestroyed || isFinishing || peer.isEmpty()) return
        if (!current()) {
            dispatch(CameraEvent.PeerChanged)
            return
        }
        starting = true
        dispatch(CameraEvent.Starting)
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            starting = false
            if (isDestroyed || isFinishing || !current()) return@addListener
            runCatching {
                val engine = future.get()
                provider = engine
                val selector = if (engine.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA))
                    CameraSelector.DEFAULT_BACK_CAMERA else CameraSelector.DEFAULT_FRONT_CAMERA
                val stream = Preview.Builder().build()
                stream.setSurfaceProvider(preview.surfaceProvider)
                val photo = ImageCapture.Builder()
                    .setCaptureMode(ImageCapture.CAPTURE_MODE_MINIMIZE_LATENCY)
                    .setTargetRotation(preview.display?.rotation ?: Surface.ROTATION_0)
                    .setJpegQuality(91).build()
                val group = UseCaseGroup.Builder().addUseCase(stream).addUseCase(photo)
                preview.viewPort?.let { group.setViewPort(it) }
                camera = engine.bindToLifecycle(this, selector, group.build())
                previewCase = stream
                capture = photo
            }.onFailure { dispatch(CameraEvent.Unavailable) }
        }, mainExecutor)
    }

    private fun releaseCamera() {
        focusCue=null
        provider?.unbind(*listOfNotNull(previewCase, capture).toTypedArray())
        capture = null
        camera = null
        previewCase = null
    }

    override fun onDestroy() {
        releaseCamera()
        super.onDestroy()
    }

    private fun shoot() {
        val photo = capture ?: return
        if (panel.working || retrying || !hasWindowFocus() || getSystemService(KeyguardManager::class.java).isDeviceLocked) return
        if (!current()) {
            dispatch(CameraEvent.PeerChanged)
            releaseCamera()
            return
        }
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            dispatch(CameraEvent.Denied)
            releaseCamera()
            return
        }
        val file = runCatching { File.createTempFile("camera-", ".jpg", cacheDir) }.getOrNull()
        if (file == null) {
            dispatch(CameraEvent.StorageFull)
            return
        }
        focusCue=null
        dispatch(CameraEvent.Shutter)
        forgetReceipt()
        photo.targetRotation = preview.display?.rotation ?: Surface.ROTATION_0
        val context = applicationContext
        val expected = peer
        val revision = generation
        val callback = object : ImageCapture.OnImageSavedCallback {
            override fun onImageSaved(result: ImageCapture.OutputFileResults) {
                // Once saved, committing the original must survive the camera closing.
                CoroutineScope(Dispatchers.IO).launch {
                    val outcome = runCatching {
                        FileTransferService.queuePhoto(context, file, expected, revision)
                    }
                    file.delete()
                    withContext(Dispatchers.Main) {
                        val id = outcome.getOrNull()
                        if (id != null) {
                            if (!current()) {
                                dispatch(CameraEvent.Switched)
                            } else {
                                val started = FileTransferService.wakePhoto(context, id)
                                delivery = CameraDelivery(id, expected, revision, started)
                                dispatch(if (started) CameraEvent.Enqueued else CameraEvent.Retained)
                            }
                        } else {
                            dispatch(when {
                                outcome.exceptionOrNull() is RetainedOriginalFailure -> CameraEvent.RetryRequired
                                Bridge.presentationGeneration.get() != revision -> CameraEvent.Switched
                                else -> CameraEvent.SaveFailed
                            })
                        }
                    }
                }
            }
            override fun onError(exception: ImageCaptureException) {
                file.delete()
                dispatch(CameraEvent.CaptureFailed)
            }
        }
        try {
            photo.takePicture(ImageCapture.OutputFileOptions.Builder(file).build(), mainExecutor, callback)
        } catch (_: RuntimeException) {
            file.delete()
            dispatch(CameraEvent.NotReady)
        }
    }

    private fun retryLast(photo: CameraDelivery, expected: OutgoingJob) {
        if (retrying || panel.working || delivery !== photo || retryable != expected ||
            !current() || !hasWindowFocus() || getSystemService(KeyguardManager::class.java).isDeviceLocked) return
        retryable = null
        retrying = true
        lifecycleScope.launch {
            try {
                val started = FileTransferService.retryPhoto(applicationContext, photo, expected)
                if (delivery !== photo || !current()) return@launch
                delivery = CameraDelivery(photo.id, photo.peer, photo.generation, started)
                dispatch(if (started) CameraEvent.Enqueued else CameraEvent.Retained)
            } catch (e: CancellationException) {
                throw e
            } catch (error: Exception) {
                if (error is BridgeFailure && (error.code == "FILE_MISSING" || error.code == "FILE_CHANGED")) {
                    if (delivery === photo && current()) {
                        forgetReceipt()
                        dispatch(CameraEvent.OriginalGone)
                    }
                } else if (delivery === photo && current()) {
                    // Re-read the actual receipt, e.g. a send completed during verification.
                    delivery = CameraDelivery(photo.id, photo.peer, photo.generation, photo.started)
                }
            } finally {
                retrying = false
            }
        }
    }

    @Composable
    private fun Viewfinder() {
        val selected by RememberedComputers.active.collectAsState()
        val epoch by Bridge.workspaceEpoch.collectAsState()
        val currentPeer = peer.isNotEmpty() && peer == selected && generation == epoch
        LaunchedEffect(peer, currentPeer) {
            if (peer.isNotEmpty() && !currentPeer) {
                forgetReceipt()
                dispatch(CameraEvent.PeerChanged)
                releaseCamera()
            }
        }
        // Observe only the last shutter's durable job. An unrelated upload
        // must not recompose the viewfinder for every progress percentage.
        val latest = delivery
        LaunchedEffect(latest, currentPeer, observing, retrying) {
            if (latest == null || !currentPeer || !observing || retrying) return@LaunchedEffect
            OutgoingJobs.changes.first {
                val item = withContext(Dispatchers.IO) {
                    runCatching { OutgoingJobs.get(applicationContext, latest.id) }.getOrNull()
                }
                if (delivery !== latest || !current() || retrying) return@first true
                val event = latest.event(item)
                retryable = item?.takeIf { latest.canRetry(it, it, peer, generation) }
                dispatch(event)
                event != CameraEvent.Waiting && event != CameraEvent.Sending &&
                    event != CameraEvent.Paused && event != CameraEvent.Retained
            }
        }
        val idleHint=if(panel.state==0 && currentPeer){
            val link by UpdateManager.watchStatus.collectAsState()
            link.cameraHint(peer,epoch)
        }else ""
        val failed = retryable
        BackHandler(enabled = panel.working || retrying) {}
        CameraControls(
            panel = panel,
            cameraReady = capture != null,
            currentPeer = currentPeer,
            destination = destination,
            onDone = { finish() },
            onRecover = ::recover,
            onShoot = ::shoot,
            preview = {
                AndroidView(factory = { preview }, modifier = Modifier.fillMaxSize())
                focusCue?.let { cue ->
                    CameraFocusIndicator(cue) { if(focusCue===cue)focusCue=null }
                }
            },
            idleHint = idleHint,
            retrying = retrying,
            onResend = if (currentPeer && latest != null && failed != null && panel.error.isBlank()) {
                { retryLast(latest, failed) }
            } else null
        )
    }

    private fun recover() {
        // The selection may have changed since the controls were measured.
        val current = current()
        when (panel.buttons(capture != null, current).action) {
            MoriCamera.OPEN_APP -> {
                startActivity(Intent(this, MainActivity::class.java))
                finish()
            }
            MoriCamera.OPEN_PERMISSIONS -> startActivity(
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + packageName))
            )
            MoriCamera.RETRY -> startCamera()
        }
    }
}
