package {
    import flash.display.BitmapData;
    import flash.display.MovieClip;
    import flash.events.Event;
    import flash.geom.Point;
    import flash.geom.Rectangle;

    public class RowCopy extends MovieClip {
        private var src:BitmapData = new BitmapData(968, 568, true, 0x800000ff);
        private var dst:BitmapData = new BitmapData(977, 573, true, 0xffff0000);
        private var solid:BitmapData = new BitmapData(974, 572, false, 0xffff0000);
        private var rect:Rectangle = new Rectangle(3, 2, 959, 559);
        private var pos:Point = new Point(11, 9);
        private var n:int;

        public function RowCopy() {
            src.setPixel32(3, 2, 0xff00ff00);
            src.setPixel32(961, 560, 0xffffffff);
            addEventListener(Event.ENTER_FRAME, step);
        }
        private function step(e:Event):void {
            if (++n <= 40) {
                dst.copyPixels(src, rect, pos);
                if (n == 40) {
                    trace(dst.getPixel32(11, 9).toString(16), dst.getPixel32(12, 9).toString(16),
                        dst.getPixel32(969, 567).toString(16), dst.getPixel32(970, 567).toString(16));
                }
            } else if (n <= 80) {
                solid.copyPixels(src, rect, pos, null, null, true);
                if (n == 41 || n == 80) {
                    trace(solid.getPixel32(11, 9).toString(16), solid.getPixel32(12, 9).toString(16),
                        solid.getPixel32(969, 567).toString(16), solid.getPixel32(970, 567).toString(16));
                }
            }
        }
    }
}
