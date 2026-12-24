package ai.pooya.pr3

import org.junit.Assert.*
import org.junit.Test

class ActiveAnswersTest {
  private val answers = ActiveAnswers()
  private var starts = 0
  private var stops = 0
  private fun begin() = answers.begin { starts++ }
  private fun finish(id: Long) = answers.finish(id) { stops++ }

  @Test fun quickAnswerCanFinishBeforeServiceDelivery() {
    finish(begin())
    assertTrue(answers.idle)
    assertEquals(1, starts)
    assertEquals(1, stops)
  }

  @Test fun lateCleanupCannotEndTheNextTurn() {
    val first = begin()
    val second = begin()
    finish(first)
    finish(first)
    assertFalse(answers.idle)
    assertEquals(1, starts)
    assertEquals(0, stops)
    finish(second)
    val third = begin()
    finish(second)
    assertEquals(1, stops)
    assertFalse(answers.idle)
    finish(third)
    assertEquals(2, starts)
    assertEquals(2, stops)
  }

  @Test fun deniedStartLeavesNoPhantomRequest() {
    val denied = runCatching { answers.begin { throw SecurityException() } }
    assertTrue(denied.isFailure)
    assertTrue(answers.idle)
    finish(begin())
    assertEquals(1, starts)
    assertEquals(1, stops)
  }
}
