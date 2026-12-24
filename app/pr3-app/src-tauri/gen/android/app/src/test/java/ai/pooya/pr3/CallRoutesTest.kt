package ai.pooya.pr3

import android.media.AudioDeviceInfo
import org.junit.Assert.*
import org.junit.Test

class CallRoutesTest {
  private val phone = CallDevice(1, AudioDeviceInfo.TYPE_BUILTIN_EARPIECE)
  private val speaker = CallDevice(2, AudioDeviceInfo.TYPE_BUILTIN_SPEAKER)
  private val car = CallDevice(3, AudioDeviceInfo.TYPE_BLUETOOTH_SCO)
  private val ble = CallDevice(4, AudioDeviceInfo.TYPE_BLE_HEADSET)
  private val media = CallDevice(5, AudioDeviceInfo.TYPE_BLUETOOTH_A2DP)
  private val wired = CallDevice(6, AudioDeviceInfo.TYPE_WIRED_HEADSET)
  private var ports = listOf(phone, speaker, media, car)
  private var active: CallDevice? = phone
  private var refuse: CallDevice? = null
  private var timeout: Runnable? = null
  private var cleared = 0
  private val requests = mutableListOf<Int>()
  private val results = mutableListOf<Boolean>()
  private val reports = mutableListOf<Pair<String, Boolean>>()
  private val routes = CallRoutes(
    available = { ports },
    active = { active?.id },
    select = { requests.add(it); it != refuse?.id },
    clear = { cleared++ },
    timer = { timeout = it },
    report = { label, loud -> reports.add(label to loud) },
  )

  private fun route(device: CallDevice) {
    active = device
    routes.routed()
  }

  @Test fun callWaitsForHandsFreeAudioAndKeepsTheSelectedHeadset() {
    routes.request(false, results::add)
    assertEquals(listOf(car.id), requests)
    route(phone)
    assertTrue(results.isEmpty())
    route(car)
    assertEquals(listOf(true), results)
    assertEquals("bluetooth" to false, reports.last())
    assertNull(timeout)
    ports = listOf(ble) + ports
    routes.devicesChanged()
    assertEquals(car.id, requests.last())
  }

  @Test fun mediaOnlyUsesThePhoneAndBleCanConnectDuringTheCall() {
    ports = listOf(phone, speaker, media)
    routes.request(false, results::add)
    assertEquals(listOf(phone.id), requests)
    assertEquals("phone" to false, reports.last())
    ports += ble
    routes.devicesChanged()
    assertEquals(ble.id, requests.last())
    route(ble)
    assertEquals("bluetooth" to false, reports.last())
    ports -= ble
    routes.devicesChanged()
    assertEquals(phone.id, requests.last())
    route(phone)
    assertEquals("phone" to false, reports.last())
  }

  @Test fun anActiveWiredHeadsetWinsOverAnIdleCar() {
    active = wired
    ports += wired
    routes.request(false, results::add)
    assertEquals(listOf(wired.id), requests)
    assertEquals("headset" to false, reports.last())
  }

  @Test fun refusalFallsBackAndDoesNotPreventAnotherAttempt() {
    refuse = car
    routes.request(false, results::add)
    assertEquals(listOf(car.id, phone.id), requests)
    assertEquals(listOf(true), results)
    assertEquals("phone" to false, reports.last())
    refuse = null
    routes.request(false, results::add)
    route(car)
    assertEquals("bluetooth" to false, reports.last())
    assertEquals(listOf(true, true), results)
  }

  @Test fun aRefusedCarStillAllowsAnAvailableHeadsetBeforeThePhone() {
    ports += wired
    refuse = car
    routes.request(false, results::add)
    assertEquals(listOf(car.id, wired.id), requests)
    assertTrue(results.isEmpty())
    route(wired)
    assertEquals(listOf(true), results)
    assertEquals("headset" to false, reports.last())
  }

  @Test fun switchingAccessoriesDuringSetupPrefersTheReplacement() {
    routes.request(false, results::add)
    ports = ports - car + wired
    routes.devicesChanged()
    assertEquals(listOf(car.id, wired.id), requests)
    route(wired)
    assertEquals(listOf(true), results)
    ports = ports - wired + car
    routes.devicesChanged()
    assertEquals(car.id, requests.last())
  }

  @Test fun aFailedFallbackCannotCycleThroughPreviouslyRefusedDevices() {
    ports = listOf(car, ble, speaker)
    active = speaker
    refuse = car
    routes.request(false, results::add)
    assertEquals(listOf(car.id, ble.id), requests)
    timeout!!.run()
    assertNull(timeout)
    assertEquals(listOf(car.id, ble.id), requests)
    assertEquals(listOf(false), results)
  }

  @Test fun aTimedOutCarDoesNotStartAnotherHandsFreeWait() {
    ports += ble
    routes.request(false, results::add)
    timeout!!.run()
    assertEquals(listOf(car.id, phone.id), requests)
    assertEquals(listOf(true), results)
    assertNull(timeout)
  }

  @Test fun missingCallbackTimesOutOnceAndCanRetry() {
    routes.request(false, results::add)
    val late = timeout!!
    late.run()
    assertEquals(1, cleared)
    assertEquals(listOf(car.id, phone.id), requests)
    assertEquals(listOf(true), results)
    assertNull(timeout)
    late.run()
    assertEquals(1, results.size)
  }

  @Test fun disconnectWhileConnectingFallsBackImmediately() {
    routes.request(false, results::add)
    ports -= car
    routes.devicesChanged()
    assertEquals(listOf(car.id, phone.id), requests)
    assertNull(timeout)
    assertEquals(listOf(true), results)
  }

  @Test fun speakerSurvivesDeviceChangesAndSwitchesBackOnlyWhenReady() {
    routes.request(true, results::add)
    route(speaker)
    ports -= car
    routes.devicesChanged()
    assertEquals("phone" to true, reports.last())
    ports += car
    routes.devicesChanged()
    assertEquals("bluetooth" to true, reports.last())
    assertEquals(listOf(speaker.id), requests)
    routes.request(false, results::add)
    assertEquals(1, results.size)
    route(car)
    assertEquals(listOf(true, true), results)
  }

  @Test fun unavailablePrivateRouteCannotUnmuteOnSpeaker() {
    ports = listOf(speaker, car)
    active = speaker
    routes.request(false, results::add)
    timeout!!.run()
    assertEquals(listOf(false), results)
    assertEquals(listOf(car.id), requests)
  }

  @Test fun aTemporarySystemSpeakerRouteDoesNotOverrideDisconnectFallback() {
    routes.request(false, results::add)
    route(car)
    route(speaker)
    ports -= car
    routes.devicesChanged()
    assertEquals(phone.id, requests.last())
    route(phone)
    assertEquals("phone" to false, reports.last())
  }

  @Test fun carAppearingDuringHandsetSetupIsReadyBeforeTheGreeting() {
    active = speaker
    ports -= car
    routes.request(false, results::add)
    ports += car
    routes.devicesChanged()
    route(phone)
    assertTrue(results.isEmpty())
    route(car)
    assertEquals(listOf(true), results)
    assertEquals(listOf(phone.id, car.id), requests)
  }

  @Test fun hangupDuringNegotiationIgnoresLateCallbacks() {
    routes.request(false, results::add)
    val late = timeout!!
    routes.close()
    routes.close()
    route(car)
    ports -= car
    routes.devicesChanged()
    late.run()
    assertEquals(listOf(false), results)
    assertEquals(1, cleared)
    assertNull(timeout)
    assertTrue(reports.isEmpty())
    assertEquals(listOf(car.id), requests)
  }
}
