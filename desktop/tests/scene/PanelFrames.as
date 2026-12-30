package {
    import flash.display.MovieClip;
    public class PanelCursor extends MovieClip {
        public function PanelCursor() { stop(); }
    }
}
package {
    import flash.display.*;
    import flash.events.Event;

    public class PanelFrames extends MovieClip {
        private var cursor:MovieClip = new PanelCursor();
        private var counter:int;
        private var entered:int;
        private var exited:int;
        private var scripts:int;
        private function runLeaf():void { scripts++; }

        public function PanelFrames() {
            for (var row:int=0; row<40; row++) {
                var group:Sprite = new Sprite();
                addChild(group);
                for (var j:int=0; j<20; j++) {
                    group.addChild(new Sprite());
                    group.addChild(new Shape());
                }
            }
            addChild(cursor);
            addEventListener(Event.FRAME_CONSTRUCTED, constructed);
            addEventListener(Event.EXIT_FRAME, exit);
            addEventListener(Event.ENTER_FRAME, advance);
        }

        private function constructed(e:Event):void { entered++; }
        private function exit(e:Event):void { exited++; }
        private function advance(e:Event):void {
            if (++counter > 24) return;
            var before:int = entered;
            var after:int = exited;
            cursor.addFrameScript(0, runLeaf);
            for (var i:int=0; i<76; i++) cursor.gotoAndStop(1);
            if (entered - before != 76 || exited - after != 76)
                trace("lost", entered - before, exited - after);
            if (counter == 24) trace("complete", counter, scripts);
        }
    }
}
