package app.tgcloud.drive

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Sizes as a person reads them.
 *
 * A drive that prints 25,854,133 B for every file forces the user to do division
 * before they can answer "is this the file I meant". These tests pin the unit
 * boundaries, because an off-by-one there turns 1,000,000 bytes into "1000 kB".
 */
class HumanBytesTest {

    @Test
    fun smallFilesStayInBytesBecauseTheirSizeIsThePoint() {
        assertEquals("0 B", humanBytes(0))
        assertEquals("1 B", humanBytes(1))
        assertEquals("999 B", humanBytes(999))
    }

    @Test
    fun theUnitChangesExactlyAtAThousand() {
        assertEquals("1.0 kB", humanBytes(1_000))
        assertEquals("1.0 MB", humanBytes(1_000_000))
        assertEquals("1.0 GB", humanBytes(1_000_000_000))
    }

    @Test
    fun aSizeNeverReadsAsAThousandOfTheSmallerUnit() {
        // The bug this guards: 999,999 printed as "999.9 kB" is fine, but
        // 1,000,000 printed as "1000.0 kB" means the promotion never happened.
        assertEquals("1.0 MB", humanBytes(999_999 + 1))
        listOf(1_000_000L, 2_500_000L, 999_999_999L).forEach { bytes ->
            val text = humanBytes(bytes)
            assertFalse(text, text.contains("1000"))
        }
    }

    @Test
    fun theBoundaryBelowAThousandPromotesInsteadOfPrintingAThousand() {
        // The bug this found: 999,999,999 divides to 999.999999 MB, passes a plain
        // `>= 1000` check, and then rounds up to "1000 MB". Promotion now happens on
        // the rounded value, so the label and the choice of unit cannot disagree.
        assertEquals("1.0 GB", humanBytes(999_999_999))
        assertEquals("1.0 TB", humanBytes(999_999_999_999))
        assertEquals("1.0 MB", humanBytes(999_999))
    }

    @Test
    fun threeDigitSizesDropTheDecimalTheyDidNotEarn() {
        // 512 MB, not 512.0 MB; 1.4 MB keeps its decimal because it means something.
        assertEquals("512 MB", humanBytes(512_000_000))
        assertEquals("1.4 MB", humanBytes(1_400_000))
    }

    @Test
    fun theSixtyMegabyteSealedTestFileReadsAsAPersonWouldSayIt() {
        // 6,291,456 bytes is the measured size of the 6 MB decrypt self-test.
        assertEquals("6.3 MB", humanBytes(6_291_456))
    }

    @Test
    fun aNegativeSizeIsZeroRatherThanACrashOrNegativeBytes() {
        assertEquals("0 B", humanBytes(-1))
        assertEquals("0 B", humanBytes(Long.MIN_VALUE))
    }

    @Test
    fun aterabyteStillHasAName() {
        assertTrue(humanBytes(5_000_000_000_000).endsWith("TB"))
    }
}
