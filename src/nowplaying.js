// Runs inside /usr/bin/osascript, which is still allowed to read MediaRemote
// (ordinary apps lost access in macOS 15.4).
//   no args          -> stream one JSON line per second
//   cmd <n>          -> send MediaRemote command n
//   seek <seconds>   -> set the playback position
ObjC.import('Foundation');
function run(argv) {
  $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/MediaRemote.framework/').load;
  if (argv[0] === 'cmd') {
    ObjC.bindFunction('MRMediaRemoteSendCommand', ['bool', ['int', 'id']]);
    $.MRMediaRemoteSendCommand(parseInt(argv[1], 10), $());
    delay(0.1);
    return;
  }
  if (argv[0] === 'seek') {
    ObjC.bindFunction('MRMediaRemoteSetElapsedTime', ['void', ['double']]);
    $.MRMediaRemoteSetElapsedTime(parseFloat(argv[1]));
    delay(0.1);
    return;
  }
  const Req = $.NSClassFromString('MRNowPlayingRequest');
  const out = $.NSFileHandle.fileHandleWithStandardOutput;
  const K = 'kMRMediaRemoteNowPlayingInfo';
  let artFor = null, artTries = 0, loader = null;
  // macOS 27 leaves the image out of nowPlayingInfo; it has to be requested
  // through a controller, whose response we then poll (JXA can't pass blocks).
  const stopArt = () => { try { if (loader) loader.endLoadingUpdates; } catch (e) {} loader = null; };
  const startArt = () => {
    stopArt();
    try {
      const cls = n => $.NSClassFromString(n);
      const cfg = cls('MRNowPlayingControllerConfiguration').alloc.initWithDestination(Req.alloc.init.destination);
      const q = cls('MRPlaybackQueueRequest').defaultPlaybackQueueRequest;
      q.artworkWidth = 400; q.artworkHeight = 400;
      cfg.requestPlaybackQueue = true;
      cfg.playbackQueueRequest = q;
      loader = cls('MRNowPlayingController').alloc.initWithConfiguration(cfg);
      loader.beginLoadingUpdates;
    } catch (e) { loader = null; }
  };
  const loadedArt = () => {
    try {
      const a = loader.response.playbackQueue.contentItems.objectAtIndex(0).artwork.imageData;
      return a.isNil() || !a.length ? null : a;
    } catch (e) { return null; }
  };
  // Exit now and then; the host restarts us, which keeps memory flat.
  for (let n = 0; n < 1800; n++) {
    let o = {};
    try {
      const item = Req.localNowPlayingItem;
      const d = item && !item.isNil() ? item.nowPlayingInfo : null;
      if (d && !d.isNil()) {
        const get = k => { const v = d.objectForKey(K + k); return v.isNil() ? null : v; };
        const val = k => { const v = get(k); return v ? ObjC.unwrap(v) : null; };
        o.title = val('Title'); o.artist = val('Artist'); o.album = val('Album');
        o.duration = Number(val('Duration')) || 0;
        o.playing = !!Req.localIsPlaying;
        let el = Number(val('ElapsedTime')) || 0;
        const ts = get('Timestamp');
        if (ts && o.playing) el += Math.max(0, -ts.timeIntervalSinceNow) * (Number(val('PlaybackRate')) || 1);
        o.elapsed = o.duration ? Math.min(el, o.duration) : el;
        try { o.app = ObjC.unwrap(Req.localNowPlayingPlayerPath.client.bundleIdentifier); } catch (e) {}
        const id = [o.title, o.artist, o.album].join('\u0001');
        if (id !== artFor) { artFor = id; artTries = 0; o.art = ''; startArt(); }
        // Artwork often lands a moment after the title.
        if (artTries < 8) {
          const a = get('ArtworkData') || loadedArt();
          if (a) { o.art = ObjC.unwrap(a.base64EncodedStringWithOptions(0)); artTries = 99; stopArt(); }
          else if (++artTries === 8) stopArt();
        }
      } else { artFor = null; }
    } catch (e) { o = { error: String(e) }; }
    out.writeData($(JSON.stringify(o) + '\n').dataUsingEncoding(4));
    delay(1);
  }
}
