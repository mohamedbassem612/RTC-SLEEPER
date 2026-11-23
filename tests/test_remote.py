"""Loopback integration test. The mock gateway cannot execute power commands."""
import base64
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import unittest
import uuid

ROOT = Path(__file__).resolve().parents[1]

class RemoteIntegration(unittest.TestCase):
    def test_phone_signin_codes_keep_oauth_on_laptop_and_require_approval(self):
        binary = ROOT/'remote/target/debug/rtc-sleeper-remote'
        with tempfile.TemporaryDirectory(prefix='rtc-enrollment-test-') as folder:
            with socket.socket() as reservation:
                reservation.bind(('127.0.0.1', 0))
                port = reservation.getsockname()[1]
            env = dict(os.environ, XDG_CONFIG_HOME=folder, RTC_MOCK_PORT=str(port))
            control = Path(folder)/'rtc-sleeper-remote/control.sock'
            def start():
                process = subprocess.Popen([str(binary), 'serve', '--mock'], env=env,
                                           stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                for _ in range(100):
                    try:
                        local('status')
                        return process
                    except OSError:
                        if process.poll() is not None:
                            self.fail('Mock service stopped during startup')
                        time.sleep(.05)
                process.terminate(); process.wait(timeout=5); process.stderr.close()
                self.fail('Mock service did not start')
            def exchange(family, address, request):
                with socket.socket(family, socket.SOCK_STREAM) as stream:
                    stream.settimeout(5); stream.connect(address)
                    stream.sendall(json.dumps(request).encode()+b'\n')
                    return json.loads(stream.makefile('rb').readline())
            def local(op, **fields):
                return exchange(socket.AF_UNIX, str(control), {'op': op, **fields})
            def remote(request):
                return exchange(socket.AF_INET, ('127.0.0.1', port), request)
            def status(token):
                return remote({'op':'status','payload':{},'token':token,
                               'id':uuid.uuid4().hex,'at':int(time.time())})
            process = start()
            try:
                self.assertFalse(local('provisioning')['result']['configured'])
                old = local('pair')['result']
                session = remote({'op':'pair','code':old['phrase'],'device':'Existing phone'})['result']
                first = local('devices')['result']['devices'][0]['id']
                local('allow', id=first)
                config = {'client_id':'fake-client', 'client_secret':'tskey-client-test-only',
                          'tags':['tag:rtc-phone']}
                configured = subprocess.run([str(binary),'configure-provisioning'], env=env,
                                            input=json.dumps(config), capture_output=True, text=True, check=True)
                self.assertTrue(json.loads(configured.stdout)['ready'])
                self.assertNotIn(config['client_secret'], configured.stdout+configured.stderr)
                self.assertTrue(status(session['token'])['ok'])
                ticket = local('pair')['result']
                self.assertTrue(ticket['enrollment'])
                self.assertGreater(len(ticket['phrase'].split()), 24)
                payload = ticket['uri'].removeprefix('rtcsleeper://connect/')
                raw = base64.urlsafe_b64decode(payload+'='*(-len(payload)%4))
                self.assertEqual(raw[0], 2)
                self.assertTrue(hashlib.sha256(raw[:-4]).digest()[:4] == raw[-4:])
                self.assertNotIn(config['client_secret'].encode(), raw)
                self.assertTrue(raw[36:-4].startswith(b'tskey-auth-'))
                self.assertLessEqual(ticket['expires']-int(time.time()), 900)
                private = Path(folder)/'rtc-sleeper-remote/mock-provisioning.json'
                self.assertEqual(private.stat().st_mode & 0o777, 0o600)
                self.assertEqual(local('pair')['result']['uri'], ticket['uri'])
                process.terminate(); process.wait(timeout=5); process.stderr.close()
                process = start()
                self.assertTrue(local('provisioning')['result']['ready'])
                self.assertEqual(local('pair')['result']['uri'], ticket['uri'])
                # Android strips the Tailscale key before sending the pairing RPC.
                pairing_uri = 'rtcsleeper://pair/'+base64.urlsafe_b64encode(raw[3:36]).decode().rstrip('=')
                paired = remote({'op':'pair','code':pairing_uri,'device':'New phone'})
                self.assertTrue(paired['ok'])
                token = paired['result']['token']
                self.assertFalse(status(token)['ok'])
                devices = local('devices')['result']['devices']
                self.assertTrue(devices[0]['allowed'])
                self.assertFalse(devices[1]['allowed'])
                local('allow', id=devices[1]['id'])
                self.assertTrue(status(token)['ok'])
                self.assertFalse(remote({'op':'pair','code':pairing_uri,'device':'Replay'})['ok'])
                self.assertFalse(remote({'op':'configure-provisioning','payload':config,'token':token,
                    'id':uuid.uuid4().hex,'at':int(time.time())})['ok'])
                fresh = local('regenerate')['result']
                self.assertNotEqual(fresh['uri'], ticket['uri'])
                self.assertTrue(local('disable')['ok'])
                self.assertFalse(local('pair')['ok'])
                self.assertFalse(status(token)['ok'])
                local('enable')
                self.assertTrue(status(token)['ok'])
                local('forget-provisioning')
                self.assertFalse(local('provisioning')['result']['configured'])
                self.assertFalse(local('pair')['result']['enrollment'])
                self.assertTrue(status(token)['ok'])
                # Damaged optional OAuth settings must not disconnect approved phones.
                private.write_text('broken optional configuration', encoding='utf-8')
                process.terminate(); process.wait(timeout=5); process.stderr.close()
                process = start()
                self.assertTrue(status(token)['ok'])
                self.assertIsInstance(local('provisioning')['result']['error'], str)
                self.assertFalse(local('pair')['ok'])
                local('disable')
                self.assertEqual(private.read_text(encoding='utf-8'), 'broken optional configuration')
                local('enable')
                local('forget-provisioning')
                self.assertIsNone(local('provisioning')['result']['error'])
            finally:
                process.terminate()
                try: process.wait(timeout=5)
                except subprocess.TimeoutExpired: process.kill(); process.wait()
                process.stderr.close()

    def test_pairing_and_commands_without_power_actions(self):
        binary = ROOT/'remote/target/debug/rtc-sleeper-remote'
        with tempfile.TemporaryDirectory(prefix='rtc-remote-test-') as folder:
            with socket.socket() as reservation:
                reservation.bind(('127.0.0.1',0))
                port = reservation.getsockname()[1]
            env = dict(os.environ, XDG_CONFIG_HOME=folder, RTC_MOCK_PORT=str(port))
            process = subprocess.Popen([str(binary), 'serve', '--mock'], env=env,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            try:
                control = Path(folder)/'rtc-sleeper-remote/control.sock'
                for _ in range(100):
                    if control.exists():
                        try:
                            with socket.create_connection(('127.0.0.1',port),timeout=.1): pass
                            break
                        except OSError: pass
                    if process.poll() is not None: self.fail(process.stderr.read().decode())
                    time.sleep(.05)
                def exchange(family, address, request):
                    with socket.socket(family, socket.SOCK_STREAM) as stream:
                        stream.settimeout(5); stream.connect(address)
                        stream.sendall(json.dumps(request).encode()+b'\n')
                        return json.loads(stream.makefile('rb').readline())
                def local(op, **fields): return exchange(socket.AF_UNIX,str(control),{'op':op, **fields})['result']
                ticket = local('pair')
                self.assertEqual(len(ticket['phrase'].split()), 24)
                self.assertTrue(ticket['uri'].startswith('rtcsleeper://pair/'))
                pair = {'op':'pair','code':ticket['phrase'],'device':'Integration test Android'}
                address = ('127.0.0.1', port)
                paired = exchange(socket.AF_INET,address,pair)
                self.assertTrue(paired['ok'])
                token = paired['result']['token']
                self.assertFalse(exchange(socket.AF_INET,address,pair)['ok'])  # single use
                self.assertNotEqual(local('pair')['phrase'],ticket['phrase'])  # burned, so a new one
                devices=local('devices')
                self.assertTrue(devices['enabled'])
                self.assertEqual(len(devices['devices']),1)
                self.assertNotIn('token',json.dumps(devices))
                def request(op,payload):
                    return {'op':op,'payload':payload,'token':token,'id':uuid.uuid4().hex,'at':int(time.time())}
                def call(op,payload):
                    reply=exchange(socket.AF_INET,address,request(op,payload))
                    self.assertTrue(reply['ok'],reply.get('error'))
                    return reply['result']
                self.assertFalse(exchange(socket.AF_INET,address,request('status',{}))['ok'])
                first=devices['devices'][0]['id']
                local('allow',id=first)
                self.assertEqual(call('status',{})['status'],'idle')
                local('block',id=first)
                self.assertFalse(exchange(socket.AF_INET,address,request('status',{}))['ok'])
                local('allow',id=first)
                self.assertEqual(call('status',{})['status'],'idle')
                local('disable')
                self.assertFalse(exchange(socket.AF_INET,address,pair)['ok'])
                self.assertFalse(exchange(socket.AF_INET,address,request('status',{}))['ok'])
                local('enable')
                self.assertEqual(call('status',{})['status'],'idle')
                local('regenerate')
                self.assertFalse(exchange(socket.AF_INET,address,pair)['ok'])
                cfg={'sleep_time':'23:00','wake_time':'07:00','now':False,'days':[0,1]}
                self.assertEqual(call('schedule',cfg)['status'],'scheduled')
                self.assertEqual(call('pause',{})['status'],'paused')
                self.assertEqual(call('resume',{})['status'],'scheduled')
                self.assertEqual(call('cancel',{})['status'],'idle')
                cfg.update(now=True,days=[])
                self.assertEqual(call('schedule',cfg)['status'],'scheduled')
                repeated=request('cancel',{})
                self.assertTrue(exchange(socket.AF_INET,address,repeated)['ok'])
                self.assertFalse(exchange(socket.AF_INET,address,repeated)['ok'])
                self.assertFalse(exchange(socket.AF_INET,address,request('shutdown',{}))['ok'])
                cfg['wake_time']='73:00'
                self.assertFalse(exchange(socket.AF_INET,address,request('schedule',cfg))['ok'])
                saved=local('pair')['phrase']
                local('block',id=first)
                local('disable')
                process.terminate()
                process.wait(timeout=5)
                process.stderr.close()
                process=subprocess.Popen([str(binary),'serve','--mock'],env=env,
                                         stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
                for _ in range(100):
                    try:
                        access=local('devices')
                        break
                    except (OSError,KeyError): time.sleep(.05)
                self.assertFalse(access['enabled'])
                self.assertFalse(access['devices'][0]['allowed'])
                self.assertEqual(local('pair')['phrase'],saved)
                self.assertFalse(exchange(socket.AF_INET,address,request('status',{}))['ok'])
                local('enable')
                self.assertFalse(exchange(socket.AF_INET,address,request('status',{}))['ok'])
                local('allow',id=first)
                self.assertEqual(call('status',{})['status'],'idle')
                local('remove',id=first)
                self.assertFalse(exchange(socket.AF_INET,address,request('status',{}))['ok'])
                self.assertEqual(local('devices')['devices'],[])
                local('revoke')
                self.assertFalse(exchange(socket.AF_INET,address,request('status',{}))['ok'])
                self.assertEqual((control.stat().st_mode & 0o777),0o600)
            finally:
                process.terminate()
                try: process.wait(timeout=5)
                except subprocess.TimeoutExpired: process.kill(); process.wait()
                process.stderr.close()

if __name__=='__main__': unittest.main()
