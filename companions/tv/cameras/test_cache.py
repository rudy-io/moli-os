import tempfile
import unittest
from unittest.mock import patch, MagicMock
import hashlib
import io
from PIL import Image
import json
import threading
import urllib.request
import urllib.error
from http.server import ThreadingHTTPServer
from pathlib import Path

from cache import ImageStore, PassageGate, valid_image, Collector, Hub, handler, has_event

fixture=io.BytesIO();Image.new('RGB',(16,12),(30,60,40)).save(fixture,format='JPEG');JPEG=fixture.getvalue()

class CacheTests(unittest.TestCase):
    def test_live_only_configuration_needs_no_hub(self):
        with tempfile.TemporaryDirectory() as folder:
            hub=MagicMock()
            c=Collector({'cameras':[{'id':'garden','source':'garden','label':'Garden','mode':'live'}]},ImageStore(folder),hub)
            c.battery_tick()
            hub.channels.assert_not_called()
            hub.capture.assert_not_called()
            self.assertEqual(c.feed()['items'][0]['status'],'offline')

    def test_sleeping_missing_and_wrong_uid_never_capture(self):
        for row in [None, {'uid':'allowed','online':0,'sleep':0}, {'uid':'allowed','online':1,'sleep':1}, {'uid':'other','online':1,'sleep':0}]:
            g=PassageGate('allowed')
            self.assertFalse(g.observe(row, False, 100))
            self.assertFalse(g.observe(row, True, 200))

    def test_boot_reconnect_and_cooldown_do_not_repeat_a_passage(self):
        g=PassageGate('allowed'); row={'uid':'allowed','online':1,'sleep':0}
        self.assertFalse(g.observe(row, True, 100))
        self.assertFalse(g.observe(row, True, 101))
        self.assertFalse(g.observe(row, False, 102))
        self.assertTrue(g.observe(row, True, 103))
        self.assertFalse(g.observe(row, True, 104))
        g.observe(row, False, 105)
        self.assertFalse(g.observe(row, True, 106))
        g.observe(None, False, 107)
        self.assertFalse(g.observe(row, True, 230))
        g.observe(row, False, 231)
        self.assertTrue(g.observe(row, True, 232))

    def test_reconnect_does_not_erase_capture_cooldown(self):
        g=PassageGate('allowed');r={'uid':'allowed','online':1,'sleep':0}
        g.observe(r,False,100);self.assertTrue(g.observe(r,True,101))
        g.reset();g.observe(r,False,102)
        self.assertFalse(g.observe(r,True,103))

    def test_image_and_timestamp_survive_restart_and_invalid_replacement(self):
        with tempfile.TemporaryDirectory() as folder:
            s=ImageStore(Path(folder));s.put('garden',JPEG,1234567890000)
            t=ImageStore(Path(folder));self.assertEqual(t.get('garden')['capturedAt'],1234567890000)
            self.assertEqual(t.image('garden'),JPEG)
            with self.assertRaises(ValueError): t.put('garden',b'error',1234567891000)
            self.assertEqual(t.image('garden'),JPEG)
            self.assertFalse(valid_image(b'\xff\xd8\xff'+b'x'*2200000+b'\xff\xd9'))

    def test_path_injection_rejected(self):
        with tempfile.TemporaryDirectory() as folder:
            s=ImageStore(Path(folder))
            for key in ['../a','a/b','A','a?b','', 'a'*40]:
                with self.assertRaises(ValueError):s.put(key,JPEG,1234567890000)

    def test_sleep_to_awake_event_is_a_new_passage(self):
        g=PassageGate('allowed');g.observe({'uid':'allowed','online':1,'sleep':1},False,100)
        self.assertTrue(g.observe({'uid':'allowed','online':1,'sleep':0},True,101))

    def test_collector_rechecks_sleep_and_never_captures_from_feed_reads(self):
        with tempfile.TemporaryDirectory() as folder:
            row={'uid':'allowed','channel':3,'online':1,'sleep':0};hub=MagicMock();hub.channels.return_value=[row];hub.events.return_value=False;hub.capture.return_value=JPEG
            clock=[0];c=Collector({'cameras':[{'id':'garden','uid':'allowed','label':'Jardin','mode':'event'}]},ImageStore(folder),hub,clock=lambda:clock[0]);clock[0]=121
            for _ in range(5):c.feed()
            hub.channels.assert_not_called();hub.capture.assert_not_called()
            c.battery_tick();hub.events.return_value=True
            hub.channels.side_effect=[[row],[{**row,'sleep':1}]]
            c.battery_tick();hub.capture.assert_not_called()

    def test_collector_captures_one_new_event_and_retains_image_during_outage(self):
        with tempfile.TemporaryDirectory() as folder:
            row={'uid':'allowed','channel':3,'online':1,'sleep':0};hub=MagicMock();hub.channels.return_value=[row];hub.events.return_value=False;hub.capture.return_value=JPEG
            clock=[0];c=Collector({'cameras':[{'id':'garden','uid':'allowed','label':'Jardin','mode':'event'}]},ImageStore(folder),hub,clock=lambda:clock[0]);clock[0]=121
            c.battery_tick();hub.events.return_value=True;c.battery_tick();c.battery_tick()
            hub.capture.assert_called_once_with(3);saved=c.store.get('garden')
            hub.channels.side_effect=OSError('unavailable');c.battery_tick()
            self.assertEqual(c.store.get('garden'),saved);self.assertEqual(c.feed()['items'][0]['status'],'error')

    def test_pin_is_checked_before_sending_credentials(self):
        h=Hub('192.0.2.4','0'*64,'secret-user','secret-password')
        with patch('cache.http.client.HTTPSConnection') as factory:
            conn=factory.return_value;conn.sock.getpeercert.return_value=b'wrong-cert'
            with self.assertRaises(ValueError):h.login()
            conn.request.assert_not_called();conn.close.assert_called_once()

    def test_http_only_serves_configured_images_to_allowed_clients(self):
        with tempfile.TemporaryDirectory() as folder:
            c=Collector({'cameras':[{'id':'garden','uid':'allowed','label':'Jardin','mode':'event'}]},ImageStore(folder),MagicMock())
            c.store.put('garden',JPEG,1234567890000);c.store.put('private',JPEG,1234567890000)
            server=ThreadingHTTPServer(('127.0.0.1',0),handler(c,{'127.0.0.1'}));thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
            root='http://127.0.0.1:'+str(server.server_port)
            try:
                with urllib.request.urlopen(root+'/cameras.json') as r:self.assertEqual(len(json.load(r)['items']),1)
                with urllib.request.urlopen(root+'/images/garden.jpg?revision=1234567890000') as r:self.assertEqual(r.read(),JPEG)
                for path in ['/images/private.jpg?revision=1234567890000','/images/../garden.jpg?revision=1','/images/garden.jpg?revision=1&url=bad','/cameras.json?token=bad']:
                    with self.assertRaises(urllib.error.HTTPError) as err:urllib.request.urlopen(root+path)
                    self.assertEqual(err.exception.code,404)
            finally:server.shutdown();server.server_close();thread.join()

    def test_marker_shaped_garbage_never_replaces_real_jpeg(self):
        with tempfile.TemporaryDirectory() as folder:
            s=ImageStore(folder);s.put('garden',JPEG,1234567890000)
            with self.assertRaises(ValueError):s.put('garden',b'\xff\xd8\xff'+b'x'*100+b'\xff\xd9',1234567891000)
            self.assertEqual(s.image('garden'),JPEG)

    def test_bad_channel_packets_fail_closed_without_killing_collector(self):
        with tempfile.TemporaryDirectory() as folder:
            row={'uid':'allowed','channel':3,'online':1,'sleep':0};hub=MagicMock();hub.channels.return_value=[row];hub.events.return_value=False
            c=Collector({'cameras':[{'id':'garden','uid':'allowed','label':'Jardin','mode':'event'}]},ImageStore(folder),hub)
            for bad in [None,{},[None],[{**row,'channel':True}],[{**row,'channel':-1}],[row,{**row,'uid':'unrequested'}],[row,{**row,'channel':4}]]:
                hub.channels.return_value=[row];c.battery_tick();hub.events.return_value=True;hub.channels.return_value=bad
                c.battery_tick();self.assertEqual(c.feed()['items'][0]['status'],'error')
            hub.capture.assert_not_called()

    def test_unknown_events_cannot_rearm_or_cross_channels(self):
        for answer in [{'value':{}},{'value':None},{'value':{'channel':2,'md':{'alarm_state':0}}},{'value':{'md':{'alarm_state':'0'}}}]:
            with self.assertRaises(ValueError):has_event(answer,3)
        self.assertFalse(has_event({'value':{'channel':3,'md':{'alarm_state':0}}},3))

    def test_restart_waits_two_minutes_and_frozen_live_frame_keeps_time(self):
        with tempfile.TemporaryDirectory() as folder:
            clock=[0];hub=MagicMock();hub.channels.return_value=[{'uid':'allowed','channel':3,'online':1,'sleep':0}];hub.events.return_value=False;hub.capture.return_value=JPEG
            config={'cameras':[{'id':'garden','uid':'allowed','label':'Jardin','mode':'event'}]};store=ImageStore(folder)
            c=Collector(config,store,hub,clock=lambda:clock[0]);c.battery_tick()
            clock[0]=121;hub.events.return_value=True;c.battery_tick();hub.capture.assert_called_once()
            d=Collector(config,store,hub,clock=lambda:clock[0]);hub.events.return_value=False;d.battery_tick()
            clock[0]=122;hub.events.return_value=True;d.battery_tick();hub.capture.assert_called_once()
            d.live_image('doorbell',JPEG,1234567890000,True);d.live_image('doorbell',JPEG,1234567900000,True)
            self.assertEqual(store.get('doorbell')['capturedAt'],1234567890000)

if __name__=='__main__': unittest.main()
