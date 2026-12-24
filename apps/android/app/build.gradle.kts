import javax.inject.Inject

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

val minSdkLevel = 29

val appVersion = "0.3.1"

val rustTargets = mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android")

val releaseAbis = setOf("arm64-v8a")

android {
    namespace = "tech.mehran.groupn"
    ndkVersion = "28.2.13676358"
    compileSdk {
        version = release(37)
    }

    defaultConfig {
        applicationId = "tech.mehran.groupn"
        minSdk = minSdkLevel
        targetSdk = 37
        versionCode = appVersion.split(".").map(String::toInt).let { (major, minor, patch) ->
            major * 1_000_000 + minor * 1_000 + patch
        }
        versionName = appVersion

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
            ndk {
                abiFilters += rustTargets.keys
            }
        }
        release {
            optimization {
                enable = false
            }
            ndk {
                abiFilters += releaseAbis
            }
        }
    }
    flavorDimensions += "channel"
    productFlavors {
        create("apk") {
            dimension = "channel"
            isDefault = true
        }
        create("play") {
            dimension = "channel"
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
    buildFeatures {
        compose = true
    }
}

dependencies {
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.camera.core)
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.lifecycle)
    implementation(libs.androidx.camera.compose)
    implementation(libs.zxing.core)
    implementation(variantOf(libs.jna) { artifactType("aar") })
    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.androidx.compose.bom))
    androidTestImplementation(libs.androidx.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.espresso.core)
    androidTestImplementation(libs.androidx.junit)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
    debugImplementation(libs.androidx.compose.ui.tooling)
}

abstract class CargoOutput : BuildService<BuildServiceParameters.None>

abstract class CargoNdkTask : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Inject abstract val files: FileSystemOperations
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val targetDir: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:Input abstract val cargo: Property<String>
    @get:Input abstract val platform: Property<Int>
    @get:Input abstract val targets: MapProperty<String, String>
    @get:Input abstract val updater: Property<Boolean>
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun build() {
        val abis = targets.get()
        exec.exec {
            workingDir = workspace.get().asFile
            environment("ANDROID_NDK_HOME", ndk.get().asFile.path)
            environment("CARGO_PROFILE_RELEASE_STRIP", "debuginfo")
            commandLine(
                listOf(cargo.get(), "ndk") + abis.keys.flatMap { listOf("-t", it) } +
                    listOf("-P", platform.get().toString(), "build", "--release", "--locked", "-p", "mobile-core", "--lib") +
                    if (updater.get()) emptyList() else listOf("--no-default-features")
            )
        }
        files.sync {
            into(outputDir)
            abis.forEach { (abi, triple) ->
                from(targetDir.file("$triple/release/libmobile_core.so")) { into(abi) }
            }
        }
    }
}

abstract class UniffiBindingsTask : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Inject abstract val files: FileSystemOperations
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Input abstract val cargo: Property<String>
    @get:InputFile abstract val library: RegularFileProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        files.delete { delete(outputDir) }
        exec.exec {
            workingDir = workspace.get().asFile
            commandLine(
                cargo.get(), "run", "-q", "--locked", "-p", "mobile-core", "--bin", "uniffi-bindgen", "--",
                "generate", "--library", library.get().asFile.path,
                "--language", "kotlin", "--no-format", "--out-dir", outputDir.get().asFile.path,
            )
        }
    }
}

abstract class NoticesTask : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Inject abstract val files: FileSystemOperations
    @get:Internal abstract val workspace: DirectoryProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun write() {
        files.delete { delete(outputDir) }
        outputDir.get().asFile.mkdirs()
        exec.exec {
            workingDir = workspace.get().asFile
            commandLine(
                "sh", "packaging/notices/notices.sh", "android",
                outputDir.file("THIRD-PARTY-NOTICES.txt").get().asFile.path,
            )
        }
    }
}

val workspaceDir = rootProject.layout.projectDirectory.dir("../..")
val cargoCommand = providers.gradleProperty("groupn.cargo").orElse("cargo")
val cargoOutput = gradle.sharedServices.registerIfAbsent("cargoOutput", CargoOutput::class) {
    maxParallelUsages = 1
}

androidComponents {
    val ndkDir = sdkComponents.ndkDirectory
    onVariants { variant ->
        val suffix = variant.name.replaceFirstChar { it.uppercase() }
        val abis = if (variant.buildType == "release") rustTargets.filterKeys { it in releaseAbis } else rustTargets
        val rustLibs = tasks.register<CargoNdkTask>("buildRustLibs$suffix") {
            workspace.set(workspaceDir)
            targetDir.set(workspaceDir.dir("target"))
            ndk.set(ndkDir)
            cargo.set(cargoCommand)
            platform.set(minSdkLevel)
            targets.set(abis)
            updater.set(variant.flavorName != "play")
            usesService(cargoOutput)
            doNotTrackState("cargo tracks the Rust sources itself")
        }
        val bindings = tasks.register<UniffiBindingsTask>("generateUniffiBindings$suffix") {
            workspace.set(workspaceDir)
            cargo.set(cargoCommand)
            library.set(rustLibs.flatMap { it.outputDir.file("${rustTargets.keys.first()}/libmobile_core.so") })
            doNotTrackState("cargo tracks the Rust sources itself")
        }
        val notices = tasks.register<NoticesTask>("generateNotices$suffix") {
            workspace.set(workspaceDir)
            doNotTrackState("notices.sh reads Cargo.lock and the notice files itself")
        }
        variant.sources.assets?.addGeneratedSourceDirectory(notices, NoticesTask::outputDir)
        variant.sources.jniLibs?.addGeneratedSourceDirectory(rustLibs, CargoNdkTask::outputDir)
        variant.sources.kotlin?.addGeneratedSourceDirectory(bindings, UniffiBindingsTask::outputDir)
    }
}