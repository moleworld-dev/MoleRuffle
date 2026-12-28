package {
    import flash.display.Loader;
    import flash.display.MovieClip;
    import flash.events.Event;
    import flash.net.URLRequest;

    public class Cycle extends MovieClip {
        private var loader:Loader = new Loader();
        private var count:int = 0;
        private var kept:Class;
        private var delay:int = 2;

        public function Cycle() {
            addChild(loader);
            addEventListener(Event.ENTER_FRAME, advance);
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, loaded);
        }

        private function advance(e:Event):void {
            if (count < 100 && --delay == 0) {
                loader.load(new URLRequest("Scene.swf"));
            }
        }

        private function loaded(e:Event):void {
            if (loader.content == null || loader.content.width != 32) {
                trace("bad scene");
                return;
            }
            count++;
            if (count == 1) {
                kept = loader.contentLoaderInfo.applicationDomain.getDefinition("Scene") as Class;
            }
            loader.unload();
            if (loader.numChildren != 0) {
                trace("bad unload");
                return;
            }
            if (count == 50) {
                var copy:MovieClip = new kept();
                if (copy.width != 32 || copy.totalFrames != 2) {
                    trace("bad class");
                    return;
                }
                kept = null;
            }
            trace("unloaded " + count);
            delay = 3;
        }
    }
}
