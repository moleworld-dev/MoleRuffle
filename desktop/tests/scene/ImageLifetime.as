package {
    import flash.display.Bitmap;
    import flash.display.Loader;
    import flash.display.MovieClip;
    import flash.events.Event;
    import flash.system.ApplicationDomain;
    import flash.utils.ByteArray;

    public class ImageLifetime extends MovieClip {
        private var loader:Loader = new Loader();
        private var png:ByteArray = new ByteArray();
        private var phase:int = 0;
        private var count:int = 0;

        public function ImageLifetime() {
            // 32 x 16，RGB 112233。测试不读文件，也不访问网络。
            var hex:String = "89504e470d0a1a0a0000000d4948445200000020000000100802000000f862ea0e0000001d49444154789c63105432a6296218b560d482510b462d18b560285800004646cc015d4173670000000049454e44ae426082";
            for (var i:int = 0; i < hex.length; i += 2)
                png.writeByte(parseInt(hex.substr(i, 2), 16));
            addChild(loader);
            addEventListener(Event.ENTER_FRAME, advance);
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, loaded);
            trace("base");
        }

        private function advance(e:Event):void {
            if (phase == 0) {
                for (var i:int = 0; i < 100; i++) {
                    loader.unload();
                    if (loader.contentLoaderInfo.applicationDomain !== null) {
                        trace("bad empty domain");
                        return;
                    }
                }
                trace("empty");
                phase = 1;
            } else if (phase == 1) {
                phase = 2;
                png.position = 0;
                loader.loadBytes(png);
            } else if (phase == 3) {
                // 宿主在 complete 之后、此帧之前已执行完整回收。
                var domain:ApplicationDomain = loader.contentLoaderInfo.applicationDomain;
                if (domain == null || domain.getDefinition("ImageLifetime") !== ImageLifetime ||
                    Bitmap(loader.content).bitmapData.getPixel(31, 15) != 0x112233) {
                    trace("bad retained image");
                    return;
                }
                loader.unload();
                if (loader.numChildren != 0) {
                    trace("bad unload");
                    return;
                }
                phase = ++count < 100 ? 1 : 4;
                trace("unloaded");
            }
        }

        private function loaded(e:Event):void {
            if (phase != 2 || !(loader.content is Bitmap) ||
                loader.content.width != 32 || loader.content.height != 16) {
                trace("bad load");
                return;
            }
            phase = 3;
            trace("loaded");
        }
    }
}
