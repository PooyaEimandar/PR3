package ai.pooya.pr3

import android.content.res.Configuration
import android.graphics.Color
import android.os.Bundle
import android.view.View
import android.webkit.WebView
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // Android 15 draws apps edge to edge and no longer resizes them for the keyboard, and
    // the webview reports no safe-area insets, so the page sits between the status bar and
    // the navigation bar or the keyboard, whichever is taller. Otherwise the window slides
    // up under the status bar while typing. Behind the bars is the page's background.
    val content = findViewById<View>(android.R.id.content)
    setBarPalette((resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
      val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime())
      view.setPadding(bars.left, bars.top, bars.right, maxOf(bars.bottom, keyboard.bottom))
      WindowInsetsCompat.CONSUMED
    }
  }

  private fun setBarPalette(dark: Boolean) {
    val bg = if (dark) Color.rgb(16, 21, 18) else Color.rgb(252, 253, 249)
    val bars = if (dark) SystemBarStyle.dark(bg) else SystemBarStyle.light(bg, Color.DKGRAY)
    enableEdgeToEdge(bars, bars)
    findViewById<View>(android.R.id.content).setBackgroundColor(bg)
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
      WebViewCompat.addWebMessageListener(webView, "PR3SystemBars", setOf("http://tauri.localhost", "https://tauri.localhost")) {
        _, message, _, mainFrame, _ ->
        if (mainFrame && message.data in setOf("white", "dark")) setBarPalette(message.data == "dark")
      }
    }
  }
}
