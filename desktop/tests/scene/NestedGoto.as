package {
    import flash.display.MovieClip;

    public class NestedGoto extends MovieClip {
        private var child:MovieClip = new MovieClip();

        public function NestedGoto() {
            addChild(child);
            addFrameScript(1, finish);
        }

        private function finish():void {
            gotoAndStop(1);
            // A child goto walks the entire stage, including this running script.
            child.gotoAndStop(1);
            trace("during=" + currentFrame);
            addFrameScript(0, returned);
        }

        private function returned():void {
            trace("after=" + currentFrame);
        }
    }
}
