package {
    import flash.display.MovieClip;
    import flash.display.BitmapData;
    import flash.events.Event;
    public class PixelChurn extends MovieClip {
        private var kept:BitmapData;
        private var frames:int;
        public function PixelChurn() {
            addEventListener(Event.ENTER_FRAME, step);
        }
        private function step(e:Event):void {
            if (++frames > 96) return;
            var tile:BitmapData = new BitmapData(1024, 512, false, 0xff123456);
            if (frames == 1) kept = tile;
            if (frames % 8 == 0) {
                var copy:BitmapData = tile.clone();
                copy.dispose();
            }
            if (frames == 96) {
                if (kept.getPixel(4, 4) != 0x123456) trace("corrupt");
                kept.dispose();
                trace("done");
            }
        }
    }
}
