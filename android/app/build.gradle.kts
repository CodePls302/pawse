import javax.inject.Inject

plugins {
    id("com.android.application")
}

// The Android half of a Rust target: https://doc.rust-lang.org/rustc/platform-support/android.html
class Abi(val name: String, val target: String, val clang: String = target)

val abis = listOf(
    Abi("arm64-v8a", "aarch64-linux-android"),
    Abi("armeabi-v7a", "armv7-linux-androideabi", "armv7a-linux-androideabi"),
    Abi("x86_64", "x86_64-linux-android"),
)

// `-Pabi=arm64-v8a` (or a comma-separated list) builds just that; the default is all three.
val wanted = (findProperty("abi") as String?)?.split(',') ?: abis.map { it.name }
val building = abis.filter { it.name in wanted }
require(building.size == wanted.size) { "unknown ABI in $wanted, choose from ${abis.map { it.name }}" }

val repositoryRoot: File = rootDir.parentFile
val version: String = Regex("""(?m)^version = "(.+)"""")
    .find(File(repositoryRoot, "Cargo.toml").readText())!!.groupValues[1]

// Only `release.yml` says `-Prelease`, after it set the version. Every other build has the code
// of the version in the repository, 10000, which the first release is above whatever its version
// is. The updater computes the same codes: crates/pawse_android/src/updates.rs.
val isRelease = hasProperty("release")
val firstRelease = 1_000_000
val versionParts = version.substringBefore('-').split('.').map { it.toInt() }
require(versionParts.size == 3 && versionParts.drop(1).all { it < 100 }) { "no version code for $version" }

android {
    namespace = "io.github.codepls302.pawse"
    compileSdk = 36
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "io.github.codepls302.pawse"
        minSdk = 26
        targetSdk = 36
        versionName = if (isRelease) version else "$version-test"
        // 1.2.3 becomes 1010203, so a release always updates the one before it.
        versionCode = (if (isRelease) firstRelease else 0) +
            versionParts.fold(0) { code, part -> code * 100 + part }
    }

    // A release key is optional and only ever comes from the environment. Without one the
    // APK is signed with this machine's debug key: installable, but not over a build that
    // was signed elsewhere.
    val keystore = System.getenv("PAWSE_ANDROID_KEYSTORE").orEmpty()
    signingConfigs {
        if (keystore.isNotEmpty()) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("PAWSE_ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("PAWSE_ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("PAWSE_ANDROID_KEY_PASSWORD")
                    ?: System.getenv("PAWSE_ANDROID_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName(if (keystore.isEmpty()) "debug" else "release")
        }
    }

    splits {
        abi {
            isEnable = true
            reset()
            include(*wanted.toTypedArray())
            isUniversalApk = false
        }
    }

    packaging {
        // Stored, page-aligned and mapped straight from the APK, never unpacked: the
        // download is larger, the space taken on the device is smaller.
        jniLibs.useLegacyPackaging = false
        // Cargo has stripped it already.
        jniLibs.keepDebugSymbols += "**/libpawse.so"
        resources.excludes += listOf("META-INF/**", "kotlin/**", "DebugProbesKt.bin")
    }

    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    lint {
        warningsAsErrors = true
        checkReleaseBuilds = false
        // The texts come from the i18n crate, and versions are bumped deliberately.
        disable += listOf("HardcodedText", "SetTextI18n", "GradleDependency", "AndroidGradlePluginVersion", "OldTargetApi")
        // No view here is inflated from XML, and lint cannot read the ABI list above.
        disable += listOf("ViewConstructor", "ChromeOsAbiSupport")
        // The annotation it asks for is in AndroidX, which this app does without.
        disable += "UseRequiresApi"
    }
}

val unusedSqlite = listOf(
    "API_ARMOR", "COLUMN_METADATA", "DBSTAT_VTAB", "FTS3", "FTS3_PARENTHESIS", "FTS5", "RTREE",
).joinToString(" ") { "-USQLITE_ENABLE_$it" }

abstract class CargoBuild @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal abstract val repository: DirectoryProperty
    @get:Input abstract val target: Property<String>
    @get:Input abstract val clang: Property<String>
    @get:Input abstract val ndk: Property<String>
    @get:Input abstract val abi: Property<String>
    @get:Input abstract val minSdk: Property<Int>
    @get:Input abstract val sqliteFlags: Property<String>
    @get:OutputDirectory abstract val output: DirectoryProperty

    init {
        // Cargo knows best what is out of date, and answers in a second when nothing is.
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        val bin = File(ndk.get(), "toolchains/llvm/prebuilt").listFiles()!!.single { it.isDirectory }.resolve("bin")
        val windows = System.getProperty("os.name").startsWith("Windows")
        val compiler = bin.resolve("${clang.get()}${minSdk.get()}-clang").path
        val suffix = if (windows) ".cmd" else ""
        val name = target.get().replace('-', '_')
        val targetDir = repository.get().dir("target/android").asFile
        exec.exec {
            workingDir = repository.get().asFile
            commandLine(
                "cargo", "build", "--locked", "--profile", "android", "--package", "pawse_android",
                "--target", target.get(), "--target-dir", targetDir.path,
            )
            environment("ANDROID_NDK_HOME", ndk.get())
            environment("ANDROID_PLATFORM", "android-${minSdk.get()}")
            environment("CC_$name", compiler + suffix)
            environment("CXX_$name", "$compiler++$suffix")
            environment("AR_$name", bin.resolve(if (windows) "llvm-ar.exe" else "llvm-ar").path)
            // SQLite's optional modules that Pawse has no use for: about 200 KB.
            environment("LIBSQLITE3_FLAGS", sqliteFlags.get())
            environment("CARGO_TARGET_${name.uppercase()}_LINKER", compiler + suffix)
        }
        val library = targetDir.resolve("${target.get()}/android/libpawse.so")
        library.copyTo(output.get().asFile.resolve("${abi.get()}/libpawse.so"), overwrite = true)
    }
}

androidComponents {
    onVariants { variant ->
        building.forEach { abi ->
            val task = tasks.register<CargoBuild>("cargo${variant.name.replaceFirstChar(Char::uppercase)}_${abi.name}") {
                group = "build"
                description = "Compiles crates/pawse_android for ${abi.name}"
                repository = repositoryRoot
                target = abi.target
                clang = abi.clang
                this.abi = abi.name
                ndk = sdkComponents.ndkDirectory.map { it.asFile.path }
                minSdk = variant.minSdk.apiLevel
                sqliteFlags = unusedSqlite
            }
            variant.sources.jniLibs?.addGeneratedSourceDirectory(task, CargoBuild::output)
        }
    }
}
