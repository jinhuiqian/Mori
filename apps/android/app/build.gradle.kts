import groovy.json.JsonSlurper

plugins { id("com.android.application"); id("org.jetbrains.kotlin.android"); id("org.jetbrains.kotlin.plugin.compose") }
// Keep the native release candidate separate from older release intermediates.
val nativeCandidate = providers.gradleProperty("moriNativeCandidate").orNull == "true"
val versionFile = rootProject.layout.projectDirectory.file("../../release-versions.json")
val releaseCatalog = JsonSlurper().parseText(providers.fileContents(versionFile).asText.get()) as Map<*, *>
val androidRelease = releaseCatalog["android"] as Map<*, *>
if (nativeCandidate) {
    layout.buildDirectory.set(layout.projectDirectory.dir("build/native-candidate"))
}
val moriNdkVersion = "28.2.13676358"
val moriAbis = listOf("arm64-v8a", "armeabi-v7a", "x86_64")
val moriLicenseAssets = layout.buildDirectory.dir("generated/mori-licenses")
val prepareMoriLicenses = tasks.register<Sync>("prepareMoriLicenses") {
    val root = rootProject.layout.projectDirectory.dir("../..")
    into(moriLicenseAssets)
    into("licenses") {
        from(root.file("LICENSE"), root.file("THIRD_PARTY_NOTICES.txt"))
        from(root.dir("assets/notices/android"), root.dir("assets/notices/shared"))
        from(root.file("assets/native/Translation/Licenses/apache-2.0.txt")) {
            rename { "Apache-2.0.txt" }
        }
    }
}
tasks.named("preBuild").configure { dependsOn(prepareMoriLicenses) }
android {
 namespace="dev.mori"; compileSdk=36
 ndkVersion=moriNdkVersion
 defaultConfig {
  testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
  applicationId = "dev.mori"
  minSdk = 29
  targetSdk = 36
  // Fixtures may simulate an older install. A distributable build never uses overrides.
  val code = androidRelease["versionCode"] as Int
  val nameFromCatalog = androidRelease["versionName"] as String
  versionCode = if (nativeCandidate) code else providers.gradleProperty("testVersionCode").orNull?.toInt() ?: code
  versionName = if (nativeCandidate) nameFromCatalog else providers.gradleProperty("testVersionName").orNull ?: nameFromCatalog
 }
 compileOptions { sourceCompatibility=JavaVersion.VERSION_17; targetCompatibility=JavaVersion.VERSION_17 }
 kotlinOptions { jvmTarget="17" }; buildFeatures { compose=true }
 buildFeatures { buildConfig=true }
 defaultConfig { ndk.abiFilters.addAll(moriAbis) }
 buildTypes.getByName("release") {
  // Remove unused Android/UI code. Preserve names at the OS and Rust boundaries.
  isMinifyEnabled = true
  proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "src/main/mori-release.pro")
 }
 sourceSets.getByName("main").assets.srcDir(rootProject.file("../../assets/native/launcher"))
 sourceSets.getByName("main").assets.srcDir(moriLicenseAssets)
 // Offline native fixtures do not need any of the pairing-test assets.
 if(providers.gradleProperty("moriRustVerification").orNull=="true") {
  sourceSets.getByName("androidTest").assets.setSrcDirs(emptyList<File>())
 }
}
// Each advertised ABI and the host-only test DLL use the same Rust source.
val moriRustSource = rootProject.layout.projectDirectory.dir("../rust/mori-android")
val moriWorkspace = rootProject.layout.projectDirectory.dir("../rust/mori-workspace")
val moriSyncSource = rootProject.layout.projectDirectory.dir("../rust/mori-sync")
val moriRustBuilder = rootProject.layout.projectDirectory.file("../../scripts/build-rust-android.ps1")
// Use the same PowerShell 7 host as the project build scripts.
val moriRustShell = "pwsh"

fun rustBuild(name: String, abiNames: List<String>, dest: Provider<Directory>): TaskProvider<Exec> {
    val offline = gradle.startParameter.isOffline
    return tasks.register<Exec>(name) {
        inputs.files(
            moriRustBuilder, moriRustSource.file("Cargo.toml"), moriRustSource.file("Cargo.lock"),
            rootProject.layout.projectDirectory.file("../rust/shared/release_feed.rs"),
            rootProject.layout.projectDirectory.file("../rust/shared/profile_upgrade.rs"),
            moriWorkspace.file("Cargo.toml"), moriWorkspace.dir("src"),
            moriRustSource.dir("src"), moriSyncSource.file("Cargo.toml"), moriSyncSource.dir("src")
        )
        inputs.property("abis", abiNames)
        inputs.property("ndk", moriNdkVersion)
        outputs.dir(dest)
        commandLine(moriRustShell, "-NoProfile", "-NonInteractive", "-File", moriRustBuilder.asFile,
            "-Abis", abiNames.joinToString(","), "-NdkVersion", moriNdkVersion,
            "-OutputDirectory", dest.get().asFile)
        if (offline) args("-Offline")
    }
}
val moriHostDir = layout.buildDirectory.dir("generated/mori-rust/host")
val moriHostBuild = rustBuild("buildMoriHostRust", listOf("host"), moriHostDir)
tasks.withType<org.gradle.api.tasks.testing.Test>().configureEach {
    dependsOn(moriHostBuild)
    inputs.dir(moriHostDir)
    systemProperty("java.library.path", moriHostDir.get().asFile.absolutePath +
        File.pathSeparator + System.getProperty("java.library.path"))
}

fun rustJni(variant: String, abis: List<String>) {
    val label = variant.replaceFirstChar { it.uppercaseChar() }
    val output = layout.buildDirectory.dir("generated/mori-rust/$variant/" + abis.joinToString("_"))
    val build = rustBuild("buildMori" + label + "Rust", abis, output)
    android.sourceSets.getByName(variant).jniLibs.srcDir(output)
    tasks.matching { it.name == "merge" + label + "JniLibFolders" }.configureEach {
        dependsOn(build)
    }
}
rustJni("debug", moriAbis)
rustJni("release", moriAbis)

dependencies {
 implementation(platform("androidx.compose:compose-bom:2025.04.01"))
 implementation("androidx.activity:activity-compose:1.10.1")
 implementation("androidx.camera:camera-camera2:1.4.2")
 implementation("androidx.camera:camera-lifecycle:1.4.2")
 implementation("androidx.camera:camera-view:1.4.2")
 implementation("androidx.compose.material3:material3")
 testImplementation("junit:junit:4.13.2")
 testImplementation("org.json:json:20240303")
 androidTestImplementation("androidx.test.ext:junit:1.2.1")
 androidTestImplementation("androidx.test:runner:1.6.2")
 androidTestImplementation("androidx.test:rules:1.6.1")
 androidTestImplementation("androidx.test.uiautomator:uiautomator:2.3.0")
 androidTestImplementation(platform("androidx.compose:compose-bom:2025.04.01"))
 androidTestImplementation("androidx.compose.ui:ui-test-junit4")
 debugImplementation("androidx.compose.ui:ui-test-manifest")
}
