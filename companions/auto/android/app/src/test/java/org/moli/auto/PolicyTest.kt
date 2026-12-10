package org.moli.auto
import org.junit.Assert.*
import org.junit.Test
class PolicyTest {
 @Test fun endpointBoundaries() { assertTrue(Policy.endpoint("https://home.example.org")); assertFalse(Policy.endpoint("http://home.example.org")); assertFalse(Policy.endpoint("https://user:pass@example.org")); assertFalse(Policy.endpoint("https://home.example.org?token=x")); assertTrue(Policy.endpoint("http://127.0.0.1:11434", true)); assertFalse(Policy.endpoint("http://127.0.0.1.evil.example",true)); }
 @Test fun noTraversalOrStaleCommands() { assertTrue(Policy.actionId("example_light")); assertFalse(Policy.actionId("../x")); assertFalse(Policy.fresh(100,20100)); assertFalse(Policy.fresh(100,99)); assertTrue(Policy.fresh(100,101)); }
 @Test fun guardedIsNotSuccess() { assertEquals("pending",Policy.result(202,false)); assertEquals("success",Policy.result(200,true)); assertEquals("error",Policy.result(500,true)); }
}
