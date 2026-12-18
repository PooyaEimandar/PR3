// Based on tauri 2.11.6 mobile/android/build.gradle.kts (MIT OR Apache-2.0).
// The SDK's build script uses kotlinOptions, removed in Kotlin 2.3. Keep the
// upstream sources, manifest, consumer rules and dependency versions together.
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

val sdk = gradle.extra["tauriAndroidSource"] as File
val sourceDir = layout.buildDirectory.dir("generated/tauri")
val sources by tasks.registering(Sync::class) {
    from(sdk.resolve("src/main/java"))
    into(sourceDir)
    filesMatching("app/tauri/AppPlugin.kt") {
        filter { line: String ->
            line.replace("this@AppPlugin.activity.onBackPressed()",
                "(this@AppPlugin.activity as AppCompatActivity).onBackPressedDispatcher.onBackPressed()")
        }
    }
    filesMatching("app/tauri/plugin/PluginHandle.kt") {
        filter { line: String ->
            line.replace("pluginCursor = pluginCursor.superclass", "pluginCursor = pluginCursor.superclass ?: break")
        }
    }
    filesMatching("app/tauri/plugin/Plugin.kt") {
        // PR3's plugins implement the activity-aware lifecycle callbacks.
        // Retire the two no-argument hooks along with their invocations.
        filter { line: String ->
            when (line.trim()) {
                "open fun onDestroy() {}", "open fun onRestart() {}", "onDestroy()", "onRestart()" -> ""
                else -> if (line.trim().startsWith("@Deprecated(\"use onDestroy(") ||
                    line.trim().startsWith("@Deprecated(\"use onRestart(")) "" else line
            }
        }
    }
}

android {
    namespace = "app.tauri"
    compileSdk = 36
    defaultConfig {
        minSdk = 21
        consumerProguardFiles(sdk.resolve("proguard-rules.pro"))
    }
    sourceSets["main"].apply {
        manifest.srcFile(sdk.resolve("src/main/AndroidManifest.xml"))
        java.setSrcDirs(listOf(sourceDir))
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures.buildConfig = true
}

tasks.named("preBuild") { dependsOn(sources) }

kotlin {
    compilerOptions.jvmTarget.set(JvmTarget.JVM_17)
}

dependencies {
    implementation("androidx.core:core-ktx:1.7.0")
    implementation("androidx.appcompat:appcompat:1.6.0")
    implementation("com.google.android.material:material:1.7.0")
    implementation("com.fasterxml.jackson.core:jackson-databind:2.15.3")
}
