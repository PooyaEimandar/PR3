// Based on tauri 2.12.4 mobile/android/build.gradle.kts (MIT OR Apache-2.0).
// Keep the SDK's dependencies and consumer rules while targeting JVM 17.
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
        // PR3's plugins use the activity-aware lifecycle callbacks. Drop only
        // the deprecated overloads and the duplicate calls to them.
        val legacyHooks = listOf("onPause", "onResume", "onStop", "onRestart", "onDestroy")
        filter { line: String ->
            val code = line.trim()
            if (legacyHooks.any { hook ->
                code == "$hook()" || code == "open fun $hook() {}" ||
                    code.startsWith("@Deprecated(\"use $hook(")
            }) "" else line
        }
    }
}

android {
    namespace = "app.tauri"
    compileSdk = 36
    defaultConfig {
        minSdk = 21
        consumerProguardFiles(sdk.resolve("consumer-rules.pro"))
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
    implementation("com.fasterxml.jackson.datatype:jackson-datatype-json-org:2.15.3") {
        exclude(group = "org.json", module = "json")
    }
}
