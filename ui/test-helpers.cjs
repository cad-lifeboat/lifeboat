'use strict';

// Only a denied loopback bind makes these integration tests unavailable.
// Keep errors from the test body outside this catch so assertions always fail.
async function listenLocally(t, server) {
  const onError = error => rejectListen(error);
  let rejectListen;
  try {
    await new Promise((resolve, reject) => {
      rejectListen = reject;
      server.once('error', onError);
      server.listen(0, '127.0.0.1', resolve);
    });
    return true;
  } catch (error) {
    if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
    t.skip('skipped: no local sockets');
    return false;
  } finally {
    server.removeListener('error', onError);
  }
}

module.exports = { listenLocally };
